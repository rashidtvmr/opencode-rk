#![forbid(unsafe_code)]
//! Native live status state (TUI-009, slice: app types).
//!
//! Pure state only: provider usage/cache counters built from normalized
//! events (never fixed zeros — observed state is distinguished from
//! never-reported), memory/context entries with sources and visibility
//! policy, MCP server lifecycle controls, quota/fallback/connectivity
//! banners, and bounded event/retention budgets. No rendering, no IO, no
//! threads; the caller executes lifecycle actions against the real daemon.
//!
//! Commit: base 5af7884. Evidence: card TUI-009 (T01 counters from
//! normalized provider events, T02 memory/context sources and visibility
//! policy, T03 MCP controls change the real service lifecycle, T04
//! quota/routing/connectivity accurate states, T05 event/retention budgets
//! without continuous polling); prior art `crates/cli/src/native_app.rs`
//! (freshness model) and `crates/sessions/src/tui_state.rs` (bounded status).

/// Retained token-event observations per counter.
pub const MAX_EVENTS: usize = 64;
/// Retained MCP server entries.
pub const MAX_MCP_SERVERS: usize = 32;
/// Retained context/memory entries.
pub const MAX_CONTEXT_ENTRIES: usize = 64;
/// Idle refresh interval in caller ticks; polling above this rate is refused.
pub const MIN_REFRESH_INTERVAL_TICKS: u64 = 30;

/// A normalized provider usage observation. Counters derive from these
/// events; a counter that never received an event is `unobserved`, not zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsageEvent {
    Input { tokens: u64 },
    Output { tokens: u64 },
    Reasoning { tokens: u64 },
    CacheRead { tokens: u64 },
    CacheWrite { tokens: u64 },
}

/// One counter with its observation state (T01: unavailable values are not
/// silently reported as measured zeros).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Counter {
    /// No normalized event ever reported this counter.
    #[default]
    Unobserved,
    /// Measured total from applied events.
    Measured(u64),
}

impl Counter {
    #[must_use]
    pub fn value(self) -> Option<u64> {
        match self {
            Counter::Unobserved => None,
            Counter::Measured(v) => Some(v),
        }
    }
}

/// Visibility policy for a context/memory source (T02).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Internal,
    Secret,
}

/// A context/memory entry shown in the status view.
#[derive(Clone, Debug)]
pub struct ContextEntry {
    pub label: String,
    pub source: String,
    pub bytes: u64,
    pub visibility: Visibility,
}

impl ContextEntry {
    /// Whether the entry may be rendered at the given policy level. Secret
    /// sources never render their content, only their footprint.
    #[must_use]
    pub fn renderable(&self, allow_internal: bool) -> bool {
        match self.visibility {
            Visibility::Public => true,
            Visibility::Internal => allow_internal,
            Visibility::Secret => false,
        }
    }
}

/// MCP server lifecycle state (T03: enable/disable/search change the real
/// service — the caller executes the returned action against the daemon).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpState {
    Enabled,
    Disabled,
    Failed,
}

/// A lifecycle action the caller must execute against the real service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpAction {
    Start(String),
    Stop(String),
}

/// An MCP server registry entry.
#[derive(Clone, Debug)]
pub struct McpServer {
    pub name: String,
    pub state: McpState,
}

/// Quota / routing / connectivity banner state (T04).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connectivity {
    Online,
    Degraded,
    Offline,
}

/// Bounded usage counters and view state.
#[derive(Debug, Default)]
pub struct StatusBoard {
    counters: [Counter; 5],
    events: Vec<UsageEvent>,
    context: Vec<ContextEntry>,
    servers: Vec<McpServer>,
    connectivity: Option<Connectivity>,
    quota_message: Option<String>,
    fallback_active: bool,
    last_refresh_tick: Option<u64>,
}

impl StatusBoard {
    #[must_use]
    pub fn new() -> Self {
        Self {
            counters: [Counter::Unobserved; 5],
            ..Self::default()
        }
    }

    /// Apply a normalized usage event. Input=0, Output=1, Reasoning=2,
    /// CacheRead=3, CacheWrite=4.
    pub fn apply_usage(&mut self, event: UsageEvent) {
        let idx = match event {
            UsageEvent::Input { .. } => 0,
            UsageEvent::Output { .. } => 1,
            UsageEvent::Reasoning { .. } => 2,
            UsageEvent::CacheRead { .. } => 3,
            UsageEvent::CacheWrite { .. } => 4,
        };
        self.counters[idx] = match (self.counters[idx], event_value(&event)) {
            (Counter::Measured(total), v) => Counter::Measured(total.saturating_add(v)),
            (Counter::Unobserved, v) => Counter::Measured(v),
        };
        if self.events.len() >= MAX_EVENTS {
            self.events.remove(0);
        }
        self.events.push(event);
    }

    /// Counter by index (0..5 per `apply_usage`).
    #[must_use]
    pub fn counter(&self, idx: usize) -> Counter {
        self.counters
            .get(idx)
            .copied()
            .unwrap_or(Counter::Unobserved)
    }

    /// Whether any usage event was ever applied.
    #[must_use]
    pub fn usage_observed(&self) -> bool {
        !self.events.is_empty()
    }

    /// Retained events (bounded).
    #[must_use]
    pub fn events(&self) -> &[UsageEvent] {
        &self.events
    }

    /// Add or replace a context entry by label (bounded; oldest dropped).
    pub fn upsert_context(&mut self, entry: ContextEntry) {
        if let Some(slot) = self.context.iter_mut().find(|e| e.label == entry.label) {
            *slot = entry;
            return;
        }
        if self.context.len() >= MAX_CONTEXT_ENTRIES {
            self.context.remove(0);
        }
        self.context.push(entry);
    }

    /// Context entries (bounded).
    #[must_use]
    pub fn context(&self) -> &[ContextEntry] {
        &self.context
    }

    /// Register or update an MCP server entry (bounded; oldest dropped).
    pub fn upsert_server(&mut self, server: McpServer) {
        if let Some(slot) = self.servers.iter_mut().find(|s| s.name == server.name) {
            slot.state = server.state;
            return;
        }
        if self.servers.len() >= MAX_MCP_SERVERS {
            self.servers.remove(0);
        }
        self.servers.push(server);
    }

    /// Enable an MCP server. Returns the lifecycle action the caller must
    /// execute; the state only flips when the caller reports success.
    pub fn enable_server(&mut self, name: &str) -> Option<McpAction> {
        self.servers
            .iter()
            .find(|s| s.name == name)
            .map(|_| McpAction::Start(name.to_string()))
    }

    /// Disable an MCP server; returns the stop action for the caller.
    pub fn disable_server(&mut self, name: &str) -> Option<McpAction> {
        self.servers
            .iter()
            .find(|s| s.name == name)
            .map(|_| McpAction::Stop(name.to_string()))
    }

    /// The caller reports the executed lifecycle outcome.
    pub fn report_server_state(&mut self, name: &str, state: McpState) {
        if let Some(slot) = self.servers.iter_mut().find(|s| s.name == name) {
            slot.state = state;
        }
    }

    /// Search MCP servers by name substring.
    #[must_use]
    pub fn search_servers(&self, needle: &str) -> Vec<&McpServer> {
        self.servers
            .iter()
            .filter(|s| s.name.contains(needle))
            .collect()
    }

    /// Servers (bounded).
    #[must_use]
    pub fn servers(&self) -> &[McpServer] {
        &self.servers
    }

    /// Update connectivity banner.
    pub fn set_connectivity(&mut self, state: Connectivity) {
        self.connectivity = Some(state);
    }

    /// Connectivity banner state.
    #[must_use]
    pub fn connectivity(&self) -> Option<Connectivity> {
        self.connectivity
    }

    /// Quota / fallback message with the fallback flag.
    pub fn set_quota(&mut self, message: String, fallback_active: bool) {
        self.quota_message = Some(message);
        self.fallback_active = fallback_active;
    }

    /// Quota message.
    #[must_use]
    pub fn quota_message(&self) -> Option<&str> {
        self.quota_message.as_deref()
    }

    /// Whether routing is currently on a fallback provider.
    #[must_use]
    pub fn fallback_active(&self) -> bool {
        self.fallback_active
    }

    /// Refresh gate: refuses more-than-budgeted polling (T05). Returns true
    /// when a refresh is allowed at this tick.
    pub fn request_refresh(&mut self, tick: u64) -> bool {
        match self.last_refresh_tick {
            Some(last) if tick.saturating_sub(last) < MIN_REFRESH_INTERVAL_TICKS => false,
            _ => {
                self.last_refresh_tick = Some(tick);
                true
            }
        }
    }
}

fn event_value(event: &UsageEvent) -> u64 {
    match event {
        UsageEvent::Input { tokens }
        | UsageEvent::Output { tokens }
        | UsageEvent::Reasoning { tokens }
        | UsageEvent::CacheRead { tokens }
        | UsageEvent::CacheWrite { tokens } => *tokens,
    }
}

/// Max chars kept per label inside a status-line item; longer labels are
/// truncated (never silently — the item keeps its brackets/badges).
pub const MAX_STATUS_LABEL: usize = 48;

fn truncate_label(s: &str) -> String {
    if s.chars().count() <= MAX_STATUS_LABEL {
        s.to_string()
    } else {
        // ponytail: char-boundary cut; upgrade to word-boundary when TUI needs it.
        s.chars().take(MAX_STATUS_LABEL).collect()
    }
}

/// Total measured input+output tokens, or `None` when neither was observed.
#[must_use]
pub fn context_tokens(board: &StatusBoard) -> Option<u64> {
    let mut total: Option<u64> = None;
    for idx in [0usize, 1] {
        if let Counter::Measured(v) = board.counter(idx) {
            total = Some(total.unwrap_or(0).saturating_add(v));
        }
    }
    total
}

/// Freshness badge: offline wins over stale; live only when the caller
/// confirms live data AND connectivity is not offline.
#[must_use]
pub fn freshness_badge(live: bool, connectivity: Option<Connectivity>) -> &'static str {
    if connectivity == Some(Connectivity::Offline) {
        "offline"
    } else if live {
        "live"
    } else {
        "stale"
    }
}

/// One-line status bar: model / context / session items plus freshness,
/// fallback, and quota badges. Every item is badged `(stale)` unless `live`;
/// offline connectivity adds `[offline]`. Pure string building, no IO.
#[must_use]
pub fn status_line(
    board: &StatusBoard,
    model: Option<&str>,
    session: Option<&str>,
    live: bool,
) -> String {
    let stale_suffix = if live { "" } else { " (stale)" };
    let model_label = truncate_label(model.unwrap_or("(none)"));
    let context_label = match context_tokens(board) {
        Some(n) => format!("{n} tokens"),
        None => "n/a".to_string(),
    };
    let session_label = truncate_label(session.unwrap_or("(none)"));
    let mut out = format!(
        "[model: {model_label}{stale_suffix}] [context: {context_label}{stale_suffix}] [session: {session_label}{stale_suffix}]"
    );
    let badge = freshness_badge(live, board.connectivity());
    out.push_str(&format!(" [{badge}]"));
    if board.fallback_active() {
        out.push_str(" [fallback]");
    }
    if let Some(msg) = board.quota_message() {
        out.push_str(&format!(" [quota: {}]", truncate_label(msg)));
    }
    out
}

/// STATE-003 retry-deadline bounds. A provider retry signal is only honoured
/// when it carries a *real* deadline; absurd or absent values never become a
/// fabricated countdown that would suppress the real error line.
pub const MAX_RETRY_DELAY_MS: u64 = 7 * 24 * 60 * 60 * 1000; // one week
pub const MAX_RETRY_ATTEMPT: u64 = 10_000;
pub const MAX_RETRY_MESSAGE_CHARS: usize = 256;

/// STATE-003 live retry-deadline producer: project a real `message.retry` wire
/// fact into footer retry state. The deadline is ALWAYS taken from a real
/// fact — an absolute `at` (Unix ms) supplied by the server, or a real
/// provider `retryAfterMs` added to the observation time. An absent/malformed
/// wire object, a missing deadline, or an absurd delay yields `None`, so a
/// generic error keeps its real `Error:` line rather than a fake countdown
/// (`native_progress::error_line` suppresses the error when a retry exists).
#[must_use]
pub fn retry_from_wire(wire: Option<&serde_json::Value>, now_ms: u64) -> Option<crate::native_progress::RetryState> {
    let wire = wire?;
    let at_ms = wire
        .get("at")
        .and_then(serde_json::Value::as_u64)
        .or_else(|| {
            let delay = wire.get("retryAfterMs").and_then(serde_json::Value::as_u64)?;
            (delay <= MAX_RETRY_DELAY_MS).then(|| now_ms.saturating_add(delay))
        })?;
    let attempt = wire
        .get("attempt")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
        .min(MAX_RETRY_ATTEMPT);
    let message: String = wire
        .get("message")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .chars()
        .take(MAX_RETRY_MESSAGE_CHARS)
        .collect();
    Some(crate::native_progress::RetryState {
        at_ms,
        attempt,
        message,
    })
}

/// STATE-003 live turn-token diagnostics flag (`debug.turn_tokens` in the
/// bounded CLI config JSON). A missing/malformed key stays `false`, which
/// keeps the token row hidden rather than showing an unsolicited counter.
#[must_use]
pub fn turn_tokens_enabled(cli_config_json: Option<&str>) -> bool {
    let Some(text) = cli_config_json else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|value| {
            value
                .get("debug")?
                .get("turn_tokens")
                .and_then(serde_json::Value::as_bool)
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_come_from_events_not_fixed_zeros() {
        let mut board = StatusBoard::new();
        // Never reported: Unobserved, not zero.
        assert_eq!(board.counter(0), Counter::Unobserved);
        assert_eq!(board.counter(0).value(), None);
        // A real event yields a measured value.
        board.apply_usage(UsageEvent::Input { tokens: 120 });
        assert_eq!(board.counter(0), Counter::Measured(120));
        // A reported zero is measured zero — distinct from unobserved.
        board.apply_usage(UsageEvent::Output { tokens: 0 });
        assert_eq!(board.counter(1), Counter::Measured(0));
        assert_eq!(board.counter(1).value(), Some(0));
        // Accumulation.
        board.apply_usage(UsageEvent::Input { tokens: 30 });
        assert_eq!(board.counter(0), Counter::Measured(150));
    }

    #[test]
    fn context_entries_identify_sources_and_enforce_visibility() {
        let mut board = StatusBoard::new();
        board.upsert_context(ContextEntry {
            label: "repo files".into(),
            source: "workspace scan".into(),
            bytes: 4096,
            visibility: Visibility::Public,
        });
        board.upsert_context(ContextEntry {
            label: "env snapshot".into(),
            source: "daemon env".into(),
            bytes: 512,
            visibility: Visibility::Internal,
        });
        board.upsert_context(ContextEntry {
            label: "credentials".into(),
            source: "keyring".into(),
            bytes: 64,
            visibility: Visibility::Secret,
        });
        // Default policy hides internal and secret content.
        let allow_internal = false;
        let renderable: Vec<bool> = board
            .context()
            .iter()
            .map(|e| e.renderable(allow_internal))
            .collect();
        assert_eq!(renderable, vec![true, false, false]);
        // Elevated policy shows internal but never secret.
        let elevated: Vec<bool> = board.context().iter().map(|e| e.renderable(true)).collect();
        assert_eq!(elevated, vec![true, true, false]);
    }

    #[test]
    fn mcp_controls_change_real_service_lifecycle() {
        let mut board = StatusBoard::new();
        board.upsert_server(McpServer {
            name: "filesystem".into(),
            state: McpState::Disabled,
        });
        // Disable returns the stop action the caller executes.
        let action = board.disable_server("filesystem");
        assert_eq!(action, Some(McpAction::Stop("filesystem".into())));
        // The caller reports success; only then does state flip.
        board.report_server_state("filesystem", McpState::Enabled);
        assert_eq!(board.servers()[0].state, McpState::Enabled);
        // Search finds by substring.
        assert_eq!(board.search_servers("file").len(), 1);
        assert_eq!(board.search_servers("nope").len(), 0);
        // Unknown server yields no action.
        assert_eq!(board.enable_server("missing"), None);
    }

    #[test]
    fn quota_fallback_and_connectivity_render_accurately() {
        let mut board = StatusBoard::new();
        assert_eq!(board.connectivity(), None);
        board.set_connectivity(Connectivity::Degraded);
        board.set_quota("rate limited; retrying on fallback".into(), true);
        assert_eq!(board.connectivity(), Some(Connectivity::Degraded));
        assert_eq!(
            board.quota_message(),
            Some("rate limited; retrying on fallback")
        );
        assert!(board.fallback_active());
    }

    #[test]
    fn refresh_respects_event_budget() {
        let mut board = StatusBoard::new();
        assert!(board.request_refresh(0));
        assert!(!board.request_refresh(10));
        assert!(board.request_refresh(MIN_REFRESH_INTERVAL_TICKS));
    }

    #[test]
    fn event_and_registry_bounds_are_enforced() {
        let mut board = StatusBoard::new();
        for i in 0..(MAX_EVENTS + 10) {
            board.apply_usage(UsageEvent::Input { tokens: i as u64 });
        }
        assert_eq!(board.events().len(), MAX_EVENTS);
        for i in 0..(MAX_MCP_SERVERS + 5) {
            board.upsert_server(McpServer {
                name: format!("srv{i}"),
                state: McpState::Enabled,
            });
        }
        assert_eq!(board.servers().len(), MAX_MCP_SERVERS);
    }

    #[test]
    fn live_status_line_has_no_stale_markers() {
        let mut board = StatusBoard::new();
        board.apply_usage(UsageEvent::Input { tokens: 120 });
        board.apply_usage(UsageEvent::Output { tokens: 30 });
        let line = status_line(&board, Some("gpt-4"), Some("sess-1"), true);
        assert!(line.contains("[model: gpt-4]"), "{line}");
        assert!(line.contains("[context: 150 tokens]"), "{line}");
        assert!(line.contains("[session: sess-1]"), "{line}");
        assert!(line.contains("[live]"), "{line}");
        assert!(!line.contains("stale"), "{line}");
        assert!(!line.contains("offline"), "{line}");
    }

    #[test]
    fn stale_status_line_badges_every_item() {
        let board = StatusBoard::new();
        let line = status_line(&board, Some("gpt-4"), Some("sess-1"), false);
        assert!(line.contains("[model: gpt-4 (stale)]"), "{line}");
        assert!(line.contains("[context: n/a (stale)]"), "{line}");
        assert!(line.contains("[session: sess-1 (stale)]"), "{line}");
        assert!(line.contains("[stale]"), "{line}");
    }

    #[test]
    fn offline_connectivity_badges_offline() {
        let mut board = StatusBoard::new();
        board.set_connectivity(Connectivity::Offline);
        assert_eq!(freshness_badge(false, board.connectivity()), "offline");
        let line = status_line(&board, None, None, false);
        assert!(line.contains("[offline]"), "{line}");
        assert!(line.contains("[model: (none) (stale)]"), "{line}");
        assert_eq!(freshness_badge(true, board.connectivity()), "offline");
    }

    #[test]
    fn quota_fallback_and_long_labels_render_bounded() {
        let mut board = StatusBoard::new();
        board.set_quota("rate limited; retrying on fallback".into(), true);
        let line = status_line(&board, Some(&"m".repeat(100)), Some("s"), true);
        assert!(line.contains("[fallback]"), "{line}");
        assert!(
            line.contains("[quota: rate limited; retrying on fallback]"),
            "{line}"
        );
        assert!(
            line.chars().count() <= 3 * (MAX_STATUS_LABEL + 20) + 64 + 32,
            "{line}"
        );
        assert!(!line.contains(&"m".repeat(100)), "{line}");
    }

    #[test]
    fn cp16_running_family_excludes_self_and_inactive_children() {
        // Upstream footer.tsx:22-28: family(sessionID) minus self, filtered to
        // `status(id) === "running"`. Nested siblings and the current child
        // count; inactive children and the session itself do not.
        let family = [
            FamilyMember {
                id: "ses_root",
                running: true,
            },
            FamilyMember {
                id: "ses_child_active",
                running: true,
            },
            FamilyMember {
                id: "ses_child_idle",
                running: false,
            },
            FamilyMember {
                id: "ses_nested_active",
                running: true,
            },
        ];
        assert_eq!(running_subagent_count(&family, "ses_root"), 2);
        assert_eq!(running_subagent_count(&family, "ses_child_active"), 2);
        // No family (no session id) yields zero, never a guess.
        assert_eq!(running_subagent_count(&[], "ses_root"), 0);
        // A family whose only running member is self yields zero.
        assert_eq!(
            running_subagent_count(
                &[FamilyMember {
                    id: "ses_root",
                    running: true
                }],
                "ses_root"
            ),
            0
        );
    }

    #[test]
    fn cp16_shell_records_count_by_session_only() {
        // Upstream footer.tsx:29-35 counts location shell records whose
        // metadata.sessionID matches; there is no shell-status filter.
        let records = [
            ShellRecord {
                session_id: "ses_a",
                status: "running",
            },
            ShellRecord {
                session_id: "ses_b",
                status: "running",
            },
            ShellRecord {
                session_id: "ses_a",
                status: "running",
            },
        ];
        assert_eq!(session_shell_count(&records, "ses_a"), 2);
        assert_eq!(session_shell_count(&records, "ses_b"), 1);
        assert_eq!(session_shell_count(&records, "ses_missing"), 0);
        assert_eq!(session_shell_count(&[], "ses_a"), 0);

        // A shell record's own status transition (running -> completed) leaves
        // the footer count identical: the projection is identity-based, not
        // status-based (`footer.tsx:29-35`).
        let transitioned = [
            ShellRecord {
                session_id: "ses_a",
                status: "completed",
            },
            ShellRecord {
                session_id: "ses_b",
                status: "running",
            },
            ShellRecord {
                session_id: "ses_a",
                status: "running",
            },
        ];
        assert_eq!(
            session_shell_count(&transitioned, "ses_a"),
            session_shell_count(&records, "ses_a"),
            "a shell status transition never changes the footer count"
        );
    }

    #[test]
    fn cp16_live_counts_labels_match_footer_pluralization() {
        // Upstream footer.tsx:27,34: `{count} subagent(s)` / `{count} shell(s)`,
        // joined by ` · ` when both exist (footer.tsx:86).
        assert_eq!(subagent_label(1).as_deref(), Some("1 subagent"));
        assert_eq!(subagent_label(2).as_deref(), Some("2 subagents"));
        assert_eq!(subagent_label(0), None);
        assert_eq!(shell_label(1).as_deref(), Some("1 shell"));
        assert_eq!(shell_label(3).as_deref(), Some("3 shells"));
        assert_eq!(shell_label(0), None);
        assert_eq!(live_counts_label(0, 0), None);
        assert_eq!(
            live_counts_label(2, 1).as_deref(),
            Some("2 subagents · 1 shell")
        );
        assert_eq!(live_counts_label(1, 0).as_deref(), Some("1 subagent"));
        assert_eq!(live_counts_label(0, 2).as_deref(), Some("2 shells"));
    }

    #[test]
    fn retry_deadline_producer_uses_real_absolute_deadline() {
        // STATE-003: an explicit `at` (server `message.retry`) is authoritative
        // and reaches the footer verbatim; the countdown is derived from it.
        let wire = serde_json::json!({"at": 1_700_000_060_000u64, "attempt": 2, "message": "rate limited"});
        let retry = retry_from_wire(Some(&wire), 1_700_000_000_000).expect("real retry");
        assert_eq!(retry.at_ms, 1_700_000_060_000);
        assert_eq!(retry.attempt, 2);
        assert_eq!(retry.message, "rate limited");
        assert_eq!(crate::native_progress::retry_seconds(retry.at_ms, 1_700_000_000_000), 60);
        // A past deadline is a real "due" label, never a fabricated future one.
        let label = crate::native_progress::retry_label(&retry, 1_700_000_999_999);
        assert!(label.contains("Retry due"), "{label}");
    }

    #[test]
    fn retry_deadline_producer_derives_from_real_retry_after_only() {
        // A real provider `retryAfterMs` is a legitimate fact; now + delay is
        // derived from it, not invented. Absurd delays are refused.
        let wire = serde_json::json!({"retryAfterMs": 5_000, "attempt": 1, "message": "busy"});
        let retry = retry_from_wire(Some(&wire), 10_000).expect("derived retry");
        assert_eq!(retry.at_ms, 15_000);
        let absurd = serde_json::json!({"retryAfterMs": MAX_RETRY_DELAY_MS + 1});
        assert!(retry_from_wire(Some(&absurd), 0).is_none());
    }

    #[test]
    fn retry_deadline_producer_never_fabricates_without_a_real_fact() {
        // STATE-003: no wire object, no deadline, or malformed input yields
        // None so an ordinary error keeps its real `Error:` line. The error
        // line is suppressed only when a genuine retry exists.
        assert!(retry_from_wire(None, 1_000).is_none());
        assert!(retry_from_wire(Some(&serde_json::json!({"attempt": 1, "message": "oops"})), 1_000).is_none());
        assert!(retry_from_wire(Some(&serde_json::json!({"at": "tomorrow"})), 1_000).is_none());
        assert!(crate::native_progress::error_line("boom", false, false, false)
            == crate::native_progress::ErrorLine::Ordinary("Error: boom".into()));
        // A real retry suppresses that error line (upstream parity).
        assert_eq!(
            crate::native_progress::error_line("boom", false, true, false),
            crate::native_progress::ErrorLine::None
        );
    }

    #[test]
    fn retry_turn_tokens_flag_defaults_off_and_reads_real_config() {
        assert!(!turn_tokens_enabled(None));
        assert!(!turn_tokens_enabled(Some(r#"{"debug":{"turn_tokens":false}}"#)));
        assert!(!turn_tokens_enabled(Some("not json")));
        assert!(turn_tokens_enabled(Some(r#"{"debug":{"turn_tokens":true}}"#)));
    }
}

/// Compact live subagent count for the footer rail (upstream `agents.tsx`).
#[must_use]
pub(crate) fn subagent_label(children: usize) -> Option<String> {
    match children {
        0 => None,
        1 => Some("1 subagent".to_owned()),
        n => Some(format!("{n} subagents")),
    }
}

/// Compact live shell count for the footer rail (upstream `shell-tab.tsx`).
#[must_use]
pub(crate) fn shell_label(children: usize) -> Option<String> {
    match children {
        0 => None,
        1 => Some("1 shell".to_owned()),
        n => Some(format!("{n} shells")),
    }
}

/// Combined live-count span: `2 agents · 1 shell`, or `None` when idle.
#[must_use]
pub(crate) fn live_counts_label(subagents: usize, shells: usize) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(agents) = subagent_label(subagents) {
        parts.push(agents);
    }
    if let Some(shells) = shell_label(shells) {
        parts.push(shells);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

/// One `session.family(sessionID)` projection for the footer's live subagent
/// count. Upstream `feature-plugins/prompt/footer.tsx:22-28` counts every
/// family member except the session itself whose status is `"running"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FamilyMember<'a> {
    pub id: &'a str,
    pub running: bool,
}

/// Upstream `footer.tsx:22-28`: nested siblings and the current child count
/// when running; the session itself and inactive children never do.
#[must_use]
#[allow(dead_code)]
pub(crate) fn running_subagent_count(family: &[FamilyMember<'_>], session_id: &str) -> usize {
    family
        .iter()
        .filter(|member| member.id != session_id && member.running)
        .count()
}

/// One shell record projection for the footer's live shell count. Upstream
/// `footer.tsx:29-35` counts the location's shell records whose
/// `metadata.sessionID` matches, regardless of the record's own status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShellRecord<'a> {
    pub session_id: &'a str,
    /// The record's own lifecycle status (`running`/`completed`/…). The footer
    /// projection deliberately ignores it, but it is carried so a status
    /// transition can be asserted to leave the count unchanged
    /// (`footer.tsx:29-35`).
    pub status: &'a str,
}

/// Upstream `footer.tsx:29-35`: shells belonging to this session, counted by
/// record identity (there is no status filter in the footer projection).
#[must_use]
#[allow(dead_code)]
pub(crate) fn session_shell_count(records: &[ShellRecord<'_>], session_id: &str) -> usize {
    records
        .iter()
        .filter(|record| record.session_id == session_id)
        .count()
}
