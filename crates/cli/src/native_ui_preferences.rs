#![forbid(unsafe_code)]
//! Small, bounded adapter for the native TUI's persisted presentation settings.
//!
//! Paths are supplied by the caller so this module never guesses a home/config
//! directory or reads a user's files as a side effect of construction.

use fs2::FileExt as _;
use rustix::{fs as rfs, process::getuid};
use serde_json::{Map, Value};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const MAX_STATE_BYTES: usize = 64 * 1024;
/// Bounds for the persisted tab store (`state/tabs.json`): at most this many
/// scopes are retained, and each session id / title is length-capped so the
/// store stays far below `MAX_STATE_BYTES`.
const MAX_TAB_SCOPES: usize = 8;
const MAX_SESSION_ID_BYTES: usize = 128;
const MAX_TAB_TITLE_BYTES: usize = 200;
/// Persisted MCP sidebar disclosure key (SIDE-09). Upstream namespaces every
/// plugin store as `plugin.${input.id}.${key}` (`plugin/api.tsx:201`) with
/// `id = "opencode.sidebar.mcp"` (`sidebar/mcp.tsx:96`) and `key = "view"`
/// (`sidebar/mcp.tsx:6`), and the value shape is `{ open: bool }`. A bare
/// `"view"` key would collide with `feature-plugins/sidebar/todo.tsx:7`,
/// which stores `view` on its own `opencode.sidebar.todo` namespace.
const MCP_SIDEBAR_VIEW_KEY: &str = "plugin.opencode.sidebar.mcp.view";
/// THEME-13: state key storing the last usable `system` terminal palette in
/// the same `kv.json` object as `theme_mode` (foreground/background + up to
/// 16 indexed slots, alpha preserved).
const SYSTEM_TERMINAL_PALETTE_KEY: &str = "system_terminal_palette";
/// Upstream terminal storage namespace. Selection is client-local and keyed
/// by session; it is never sent to the daemon as a global "current terminal".
pub const TERMINAL_SELECTION_KEY: &str = "plugin.opencode.terminal.selection";
const LEGACY_TERMINAL_SELECTION_KEYS: [&str; 3] = [
    "terminal-selection",
    "selected-terminal",
    "plugin.opencode.terminal.selected",
];
const MAX_TERMINAL_SELECTION_SESSIONS: usize = 128;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

// THEME-13 production wiring. The shipped native loop resolves `state_path`
// and calls `UiPreferences::load(&config_paths, &state_path)` before it builds
// the first-paint theme. Recording that path plus the last usable palette and
// system selection here lets (a) the built-in resolver paint a cached `system`
// palette on the very first frame and (b) `SystemThemeState::cold_start(None,
// ..)` — the exact call the shipped binary makes — attach the same palette plus
// its write-back path, without editing the out-of-grant main loop. Thread-local
// storage isolates concurrent boots; each native loop owns its state file.
thread_local! {
    static ACTIVE_STATE_PATH: RefCell<Option<PathBuf>> = RefCell::new(None);
    static BOOT_CACHED_PALETTE: RefCell<Option<crate::native_theme_runtime::TerminalPalette>> =
        RefCell::new(None);
    static SYSTEM_THEME_ACTIVE: Cell<bool> = Cell::new(false);
}

/// THEME-13: record the client state file resolved for this boot. Called by
/// `UiPreferences::load`, which production always runs before first paint.
pub(crate) fn set_active_state_path(path: &Path) {
    ACTIVE_STATE_PATH.with(|slot| *slot.borrow_mut() = Some(path.to_path_buf()));
}

/// THEME-13: the client state file registered by the current boot's `load`, if
/// any. `None` on a thread that never loaded preferences (then fail closed).
pub(crate) fn active_state_path() -> Option<PathBuf> {
    ACTIVE_STATE_PATH.with(|slot| slot.borrow().clone())
}

/// THEME-13: stage the last usable palette for this boot's first paint. Called
/// by `UiPreferences::load` from the state file it already reads.
pub(crate) fn set_boot_cached_palette(
    palette: Option<crate::native_theme_runtime::TerminalPalette>,
) {
    BOOT_CACHED_PALETTE.with(|slot| *slot.borrow_mut() = palette);
}

/// THEME-13: record that the boot selected the `system` theme. Called by
/// `UiPreferences::load` (persisted `theme_mode == "system"`) and `cli_theme`
/// (CLI `theme.mode == "system"`). Only a system boot consumes the cache.
///
/// This is an OR accumulator: the main loop treats the persisted and the CLI
/// selection as a disjunction, so either site may only *raise* the flag. A
/// stale `true` cannot leak across boots because [`reset_boot_theme_state`]
/// clears every boot-scoped registration at the start of `load`.
pub(crate) fn set_system_theme_active(active: bool) {
    if active {
        SYSTEM_THEME_ACTIVE.with(|flag| flag.set(true));
    }
}

/// THEME-13: clear all boot-scoped registrations. `load` calls this at the
/// start of every boot, so a second native boot on the same thread cannot
/// inherit a stale system selection or palette from a previous one (the
/// thread-locals are process-lifetime, boots are not). Always compiled so the
/// exact production reset is exercised by tests, not just the `not(test)`
/// staging call site.
pub(crate) fn reset_boot_theme_state() {
    ACTIVE_STATE_PATH.with(|slot| *slot.borrow_mut() = None);
    BOOT_CACHED_PALETTE.with(|slot| *slot.borrow_mut() = None);
    SYSTEM_THEME_ACTIVE.with(|flag| flag.set(false));
}

/// THEME-13: the first-paint `system` theme consumed from the boot cache. This
/// runs in `RuntimeTheme::builtin_default`, the resolver the shipped loader
/// calls for a `system` selection. The cache is taken at most once per boot so
/// later built-in resolutions (picker, error fallback) are unchanged.
pub(crate) fn take_boot_system_theme(
    startup: crate::native_theme_runtime::ThemeMode,
) -> Option<crate::native_theme_runtime::RuntimeTheme> {
    // Always consume both registrations, even on a fresh install with no cache,
    // so a later built-in resolution never inherits a stale system selection.
    let palette = BOOT_CACHED_PALETTE.with(|slot| slot.borrow_mut().take());
    let system = SYSTEM_THEME_ACTIVE.with(|flag| {
        let active = flag.get();
        flag.set(false);
        active
    });
    let palette = palette?;
    if !system {
        return None;
    }
    use crate::native_theme_runtime::RuntimeTheme;
    let mode = palette.mode().unwrap_or(startup);
    let resolved = palette.system_palette(mode)?;
    Some(RuntimeTheme::system(resolved, mode))
}

/// THEME-13 test isolation only. Production registrations are process-lifetime
/// (one native boot per thread), but libtest reuses worker threads. Only the
/// new THEME-13 tests call this; pre-existing tests never register values in
/// test builds (`load`/`cli_theme` staging is `cfg(not(test))`, though `load`
/// always resets via [`reset_boot_theme_state`]).
#[cfg(test)]
pub(crate) fn clear_active_state_path() {
    reset_boot_theme_state();
}

/// Resolved `tabs.scope` (`config/index.tsx:193-195,334`, default `cwd`) and
/// the store key it selects (`context/session-tabs.tsx:105-113,115-118`):
/// `global` persists one shared layout, `cwd` a separate set per working
/// directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabPersistenceScope<'a> {
    Global,
    Cwd(&'a str),
}

impl<'a> From<&'a str> for TabPersistenceScope<'a> {
    fn from(value: &'a str) -> Self {
        TabPersistenceScope::Cwd(value)
    }
}

/// A `tui.prompt.max_width` value. `None` means use the pinned upstream default
/// of 75 columns; `Auto` means max(75, floor(terminal width * .7)).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PromptWidth {
    Auto,
    Fixed(u16),
}

/// THEME-16: the resolved `terminal.copy` policy that drives selection copy
/// (`packages/tui/src/util/selection.ts` + `ui/dialog.tsx:205-213`). `Select`
/// copies on left release (copy-on-select), `Manual` copies only on right press.
/// Upstream's win32 default is `Manual`; elsewhere it is `Select`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalCopy {
    Select,
    Manual,
}

impl TerminalCopy {
    /// Resolve the raw `terminal.copy` value. Only the two upstream literals are
    /// meaningful; an absent or unknown value resolves to the platform default
    /// (`Manual` on win32, `Select` elsewhere).
    pub fn from_config(value: Option<&str>, windows: bool) -> Self {
        match value {
            Some("manual") => TerminalCopy::Manual,
            Some("select") => TerminalCopy::Select,
            _ => {
                if windows {
                    TerminalCopy::Manual
                } else {
                    TerminalCopy::Select
                }
            }
        }
    }

    /// `true` when copy-on-select is disabled, i.e. only a right press copies.
    pub fn copy_on_select_disabled(self) -> bool {
        matches!(self, TerminalCopy::Manual)
    }
}

/// CP-28: build the ONE live composer keymap from the raw TUI `keybinds`
/// overrides (`config/index.tsx:78` `Schema.optional(TuiKeybind.KeybindOverrides)`).
/// Upstream resolves each command's binding list with `TuiKeybind.parse` +
/// `createBindingLookup` (`config/index.tsx:293,313`): an override *replaces*
/// the whole default set of its command, and `false` / `"none"` disables the
/// command with **no component fallback** (`config/keybind.ts:128-280`).
///
/// [`crate::native_composer::KeymapDefaults`] stores only static chord
/// literals, so a configured chord is honored when it is one of the chords the
/// native decoder can actually produce (the bounded table below); an unknown
/// chord keeps the upstream default. A disable always wins. No config, or a
/// non-object value, yields exactly `KeymapDefaults::upstream()` and preserves
/// the frozen default keymap behavior.
#[must_use]
pub(crate) fn keymap_defaults(overrides: Option<&Value>) -> crate::native_composer::KeymapDefaults {
    use crate::native_composer::{Binding, KeymapAction, KeymapDefaults};

    let mut defaults = KeymapDefaults::upstream();
    let Some(object) = overrides.and_then(Value::as_object) else {
        return defaults;
    };
    for (key, value) in object {
        let Some(action) = keymap_action(key) else { continue };
        let Some(binding) = keymap_binding(value) else { continue };
        defaults.configure(action, binding);
    }
    defaults
}

/// CP-28: map an override key to the composer action it configures. Both the
/// `input_submit` and `input.submit` spellings occur upstream (cf.
/// `native_navigation::tab_overridden_command`), so both are accepted. Unknown
/// keys are inert config: they never disturb a frozen default binding.
fn keymap_action(key: &str) -> Option<crate::native_composer::KeymapAction> {
    use crate::native_composer::KeymapAction as A;
    Some(match key {
        "prompt_submit" | "prompt.submit" => A::PromptSubmit,
        "input_submit" | "input.submit" => A::InputSubmit,
        "input_complete" | "input.complete" => A::Complete,
        "agent_cycle" | "agent.cycle" => A::CycleAgent,
        "input_clear" | "input.clear" => A::Clear,
        _ => return None,
    })
}

/// CP-28: one `BindingValueSchema` override (`config/v1/keybind.ts:36-41`).
/// `false`, `"none"` or an empty array disables the command; a chord or a
/// `KeyStroke` object replaces its default set. Only chords the native decoder
/// can emit have a `Binding::Chord(&'static str)` representation; an array
/// contributes its first representable chord, and an unrepresentable chord
/// leaves the default intact rather than leaking an interned string.
fn keymap_binding(value: &Value) -> Option<crate::native_composer::Binding> {
    use crate::native_composer::Binding;
    match value {
        Value::Bool(false) => Some(Binding::Disabled),
        Value::String(text) if text.trim().eq_ignore_ascii_case("none") => Some(Binding::Disabled),
        Value::Array(items) if items.is_empty() => Some(Binding::Disabled),
        Value::Array(items) => items.iter().find_map(normalized_static_chord).map(Binding::Chord),
        value => normalized_static_chord(value).map(Binding::Chord),
    }
}

/// CP-28: normalize one chord spec (a string or a `KeyStroke` object) to the
/// canonical grammar and resolve it to one of the bounded static chord
/// literals the native decoder actually emits. `meta`/`option` map to `alt`;
/// `super`/`hyper` have no native chord and drop the binding.
fn normalized_static_chord(value: &Value) -> Option<&'static str> {
    const CHORDS: &[&str] = &[
        "return", "shift+return", "ctrl+return", "alt+return", "ctrl+j", "tab", "shift+tab",
        "ctrl+c", "ctrl+d", "escape", "ctrl+a", "ctrl+e", "ctrl+k", "ctrl+u", "ctrl+b",
        "ctrl+p", "ctrl+n", "up", "down", "<leader>", "<leader>return", "<leader>e",
        "<leader>i", "<leader>w",
    ];
    let normalized = match value {
        Value::String(text) => normalize_chord_text(text)?,
        Value::Object(object) => {
            let key = object.get("key").and_then(Value::as_str)?;
            let mut parts = Vec::new();
            if object.get("ctrl").and_then(Value::as_bool).unwrap_or(false) {
                parts.push("ctrl");
            }
            if object.get("shift").and_then(Value::as_bool).unwrap_or(false) {
                parts.push("shift");
            }
            if object
                .get("alt")
                .or_else(|| object.get("meta"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                parts.push("alt");
            }
            parts.push(key.trim());
            normalize_chord_text(&parts.join("+"))?
        }
        _ => return None,
    };
    CHORDS.iter().copied().find(|chord| *chord == normalized)
}

/// CP-28: lowercase key names with canonical modifier order `ctrl`, `shift`,
/// `alt`, matching the pinned defaults (`ctrl+shift+tab`, `alt+shift+down`,
/// `config/keybind.ts:113-116`). A `<leader>` sequence stays verbatim.
fn normalize_chord_text(text: &str) -> Option<String> {
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    let mut leader = false;
    let mut keys: Vec<String> = Vec::new();
    for part in text.split('+') {
        match part.trim().to_ascii_lowercase().as_str() {
            "" => {}
            "ctrl" | "control" => ctrl = true,
            "shift" => shift = true,
            "alt" | "meta" | "option" => alt = true,
            "super" | "hyper" | "command" | "cmd" => return None,
            "<leader>" if keys.is_empty() => leader = true,
            key => keys.push(key.to_owned()),
        }
    }
    if keys.is_empty() {
        return None;
    }
    let mut out = String::new();
    if leader {
        out.push_str("<leader>");
    }
    if ctrl {
        out.push_str("ctrl+");
    }
    if shift {
        out.push_str("shift+");
    }
    if alt {
        out.push_str("alt+");
    }
    out.push_str(&keys.join("+"));
    Some(out)
}

#[cfg(test)]
mod cp28_keymap_defaults_tests {
    use super::*;
    use crate::native_composer::KeymapAction as A;

    /// RED before: `keybinds` was surfaced as raw JSON but never built into a
    /// live keymap, so `{"keybinds":{"input_submit":false}}` had no effect.
    /// GREEN after: one `KeymapDefaults` is built from the overrides and
    /// disabling `input_submit` leaves no chord for `return` — with no
    /// component fallback — while every other live action keeps its default.
    #[test]
    fn cp28_keybind_overrides_build_live_keymap_defaults() {
        let defaults = keymap_defaults(None);
        assert_eq!(defaults.dispatch("return"), Some(A::InputSubmit));
        assert_eq!(defaults.dispatch("tab"), Some(A::Complete));
        assert_eq!(defaults.dispatch("shift+tab"), Some(A::CycleAgent));
        assert_eq!(defaults.dispatch("ctrl+c"), Some(A::Clear));
        assert_eq!(defaults.chord(A::PromptSubmit), None);

        let disabled = keymap_defaults(Some(&serde_json::json!({"input_submit": false})));
        assert_eq!(disabled.chord(A::InputSubmit), None);
        assert_eq!(disabled.dispatch("return"), None, "no submit fallback");
        assert_eq!(disabled.dispatch("tab"), Some(A::Complete));
        assert_eq!(disabled.dispatch("shift+tab"), Some(A::CycleAgent));
        assert_eq!(disabled.dispatch("ctrl+c"), Some(A::Clear));

        // Both upstream spellings and the `"none"` literal disable identically.
        let dotted = keymap_defaults(Some(&serde_json::json!({"input.submit": "none"})));
        assert_eq!(dotted.chord(A::InputSubmit), None);
        let empty = keymap_defaults(Some(&serde_json::json!({"input_submit": []})));
        assert_eq!(empty.chord(A::InputSubmit), None);
    }

    /// An override replaces the whole default chord set of its command, so a
    /// representable new chord moves the action and unbinds the old one.
    /// Unrepresentable chords and non-object config preserve the frozen keymap.
    #[test]
    fn cp28_keybind_chord_remap_and_malformed_overrides() {
        let remapped = keymap_defaults(Some(&serde_json::json!({"agent_cycle": "ctrl+e"})));
        assert_eq!(remapped.dispatch("shift+tab"), None);
        assert_eq!(remapped.dispatch("ctrl+e"), Some(A::CycleAgent));

        let array = keymap_defaults(Some(&serde_json::json!({
            "input_submit": ["ctrl+return"]
        })));
        assert_eq!(array.dispatch("ctrl+return"), Some(A::InputSubmit));
        assert_eq!(array.dispatch("return"), None, "the override replaces the default");

        let defaults = keymap_defaults(None);
        for bad in [
            serde_json::json!("nope"),
            serde_json::json!({"unknown": false}),
            serde_json::json!({"input_submit": {"key": "\"", "meta": true}}),
        ] {
            assert_eq!(keymap_defaults(Some(&bad)), defaults);
        }
    }
}

/// Values read from the ordered TUI config files and OpenTUI's `kv.json` state.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UiPreferences {
    pub prompt_width: Option<PromptWidth>,
    /// `prompt.paste` (`config/index.tsx:144`,
    /// `Schema.Literals(["compact", "full"])`). The live source for the CP-36
    /// fold decision (`prompt/index.tsx:1463`): only the exact value `"full"`
    /// disables folding; every other value (including unset) folds.
    pub prompt_paste: Option<String>,
    /// `tui.json` theme takes precedence over the persisted `kv.json` choice.
    pub theme: Option<String>,
    pub sidebar_hidden: bool,
    /// SIDE-09: persisted MCP sidebar disclosure (`sidebar/mcp.tsx:6/25-31`
    /// `storage.store("view", { initial: { open: true } })`, namespaced
    /// `plugin.opencode.sidebar.mcp.view` per `plugin/api.tsx:201`). `None`
    /// means never persisted, so the caller keeps the upstream default
    /// `open: true`; `Some(bool)` seeds the view before the first `apply_mcp`.
    pub mcp_sidebar_open: Option<bool>,
    pub theme_mode: Option<String>,
    pub theme_mode_lock: Option<String>,
    pub vertical_tabs_width: Option<u16>,
    /// Getting-started onboarding dismissal (`footer.tsx:11-16`
    /// `storage.store("getting-started", { initial: { dismissed: false } })`,
    /// set by the `sidebar.footer.getting-started.dismiss` mouse-up). Persisted
    /// beside the other TUI state under the exact upstream key/value shape
    /// `"getting-started": {"dismissed": bool}`.
    pub onboarding_dismissed: bool,
    /// Raw `tui.cursor` object from the merged config files, when present.
    /// Kept as JSON so this module stays independent of the theme runtime's
    /// `CursorConfig`; the caller parses it with
    /// [`crate::native_theme_runtime::CursorConfig::from_json`] (THEME-14).
    pub cursor: Option<Value>,
    /// THEME-16: raw `terminal.copy` value (`"select"` / `"manual"`) from the
    /// merged config files. Resolved with [`TerminalCopy::from_config`] beside
    /// the legacy `OPENCODE_EXPERIMENTAL_DISABLE_COPY_ON_SELECT` flag at both
    /// selection-copy sites.
    pub terminal_copy: Option<String>,
    /// `tui.animations` (`config/index.tsx:250` `animations?: boolean`,
    /// consumed as `config.animations ?? true`). `None` means the config did
    /// not set it, so the caller resolves to the upstream default `true`.
    /// Drives reduced-motion tab/hover paint (TAB-24) and the existing
    /// spinner/status fallbacks.
    pub animations: Option<bool>,
    /// DIALOG-13: the session picker's persisted `allProjects` scope
    /// (`dialog-session-list.tsx:42-46`
    /// `useStorage().store("session-list", { initial: { allProjects:
    /// config.tabs?.scope !== "cwd" } })`, persisted by the `ctrl+a` binding
    /// at `:224-230`). `None` means the store was never written, so the caller
    /// falls back to the config-derived default `tabs.scope !== "cwd"`.
    pub session_all_projects: Option<bool>,
    /// TAB-23: raw TUI `keybinds` overrides (`config/index.tsx:78`,
    /// `Schema.optional(TuiKeybind.KeybindOverrides)`). Kept as raw JSON like
    /// `cursor`; the caller validates entries and resolves the live
    /// `session.tab.*` chord table with
    /// [`crate::native_navigation::tab_bindings`].
    pub keybinds: Option<Value>,
    /// Bounded diagnostics for config/state files skipped during startup.
    pub diagnostics: Vec<String>,
}

/// Read the real CLI document and recursively overlay inline config. Objects
/// merge field-by-field; arrays/scalars replace. This is the same document
/// used by terminal/shell keybinds, not a second keymap-specific parser.
fn merged_cli_document(cli_path: Option<&Path>, inline: Option<&str>) -> Option<Value> {
    fn read(text: &str) -> Option<Value> {
        if text.len() > MAX_CONFIG_BYTES {
            return None;
        }
        parse_jsonc_value(text).ok()
    }
    let mut merged = None;
    if let Some(path) = cli_path {
        let mut budget = crate::native_ui_budget::ReadBudget::default();
        if let Ok(Some(text)) = budget.read(path, MAX_CONFIG_BYTES, "CLI config") {
            merged = read(&text);
        }
    }
    if let Some(text) = inline.filter(|text| !text.is_empty()) {
        if let Some(overlay) = read(text) {
            match merged {
                Some(base) => merged = Some(deep_merge(base, overlay)),
                None => merged = Some(overlay),
            }
        }
    }
    merged
}

fn deep_merge(mut base: Value, overlay: Value) -> Value {
    match (base.as_object_mut(), overlay) {
        (Some(base), Value::Object(overlay)) => {
            for (key, value) in overlay {
                if let Some(previous) = base.remove(&key) {
                    base.insert(key, deep_merge(previous, value));
                } else {
                    base.insert(key, value);
                }
            }
            Value::Object(std::mem::take(base))
        }
        (_, overlay) => overlay,
    }
}

fn normalize_dock_chord(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Object(object) => {
            let key = object.get("key").and_then(Value::as_str)?;
            let mut parts = Vec::new();
            if object.get("ctrl").and_then(Value::as_bool).unwrap_or(false) {
                parts.push("ctrl".to_owned());
            }
            if object.get("shift").and_then(Value::as_bool).unwrap_or(false) {
                parts.push("shift".to_owned());
            }
            if object
                .get("alt")
                .or_else(|| object.get("meta"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                parts.push("alt".to_owned());
            }
            parts.push(key.to_owned());
            parts.join("+")
        }
        _ => return None,
    };
    let mut modifiers = Vec::new();
    let mut keys = Vec::new();
    for part in text.split('+') {
        match part.trim().to_ascii_lowercase().as_str() {
            "" => {}
            "ctrl" | "control" => {
                if !modifiers.iter().any(|item| item == "ctrl") {
                    modifiers.push("ctrl");
                }
            }
            "shift" => {
                if !modifiers.iter().any(|item| item == "shift") {
                    modifiers.push("shift");
                }
            }
            "alt" | "meta" | "option" => {
                if !modifiers.iter().any(|item| item == "alt") {
                    modifiers.push("alt");
                }
            }
            "super" | "hyper" | "command" | "cmd" => return None,
            key => keys.push(key.to_owned()),
        }
    }
    if keys.len() != 1 || keys[0].is_empty() || keys[0].len() > 32 {
        return None;
    }
    modifiers.extend(keys);
    Some(modifiers.join("+"))
}

fn dock_binding_values(value: &Value) -> Vec<String> {
    match value {
        Value::Bool(false) => Vec::new(),
        Value::String(text) if text.trim().eq_ignore_ascii_case("none") => Vec::new(),
        Value::Array(items) => items.iter().filter_map(normalize_dock_chord).collect(),
        value => normalize_dock_chord(value).into_iter().collect(),
    }
}

fn dock_command_bindings(
    overrides: Option<&Value>,
    names: &[&str],
    defaults: &[&str],
) -> Vec<String> {
    let Some(object) = overrides.and_then(Value::as_object) else {
        return defaults.iter().map(|binding| (*binding).to_owned()).collect();
    };
    for name in names {
        let normalized = name.replace('.', "_");
        for (key, value) in object {
            if key == name || key == &normalized {
                return dock_binding_values(value);
            }
        }
    }
    defaults.iter().map(|binding| (*binding).to_owned()).collect()
}

fn terminal_selection_sessions(state: &Map<String, Value>) -> BTreeMap<String, String> {
    let mut selected = BTreeMap::new();
    if let Some(sessions) = state
        .get(TERMINAL_SELECTION_KEY)
        .and_then(|value| value.get("sessions"))
        .and_then(Value::as_object)
    {
        for (session, terminal) in sessions {
            if session.len() <= 128 && !session.chars().any(char::is_control) {
                if let Some(terminal) = terminal.as_str().and_then(|value| {
                    opencode_rk_contracts::TerminalId::parse(value).ok().map(|id| id.to_string())
                }) {
                    selected.insert(session.clone(), terminal);
                }
            }
        }
    }
    for key in LEGACY_TERMINAL_SELECTION_KEYS {
        let Some(value) = state.get(key) else {
            continue;
        };
        if let Some(sessions) = value.as_object() {
            for (session, terminal) in sessions {
                if session.len() <= 128 && !session.chars().any(char::is_control) {
                    if let Some(terminal) = terminal.as_str().and_then(|value| {
                        opencode_rk_contracts::TerminalId::parse(value).ok().map(|id| id.to_string())
                    }) {
                        selected.entry(session.clone()).or_insert(terminal);
                    }
                }
            }
        } else if let Some(terminal) = value.as_str().and_then(|value| {
            opencode_rk_contracts::TerminalId::parse(value).ok().map(|id| id.to_string())
        }) {
            // Legacy single-process shape: bind it to the caller's session at
            // migration time rather than inventing a global selection.
            selected.entry("*legacy*".into()).or_insert(terminal);
        }
    }
    selected
}

impl UiPreferences {
    /// Root `keybinds` from the recursively merged disk+inline CLI document.
    #[must_use]
    pub fn keybinds(cli_path: Option<&Path>, inline: Option<&str>) -> Option<Value> {
        merged_cli_document(cli_path, inline)?.get("keybinds").cloned()
    }

    /// Live terminal command table, including the upstream `k`/`j` aliases.
    #[must_use]
    pub fn terminal_shortcuts(overrides: Option<&Value>) -> crate::native_dock::TerminalShortcuts {
        crate::native_dock::TerminalShortcuts {
            up: dock_command_bindings(
                overrides,
                &["composer.terminal.up", "composer_terminal_up"],
                &["up", "k"],
            ),
            down: dock_command_bindings(
                overrides,
                &["composer.terminal.down", "composer_terminal_down"],
                &["down", "j"],
            ),
            select: dock_command_bindings(
                overrides,
                &["composer.terminal.select", "composer_terminal_select"],
                &["return"],
            ),
        }
    }

    /// Live shell up/down command sets from the same merged config document.
    #[must_use]
    pub fn shell_navigation_bindings(overrides: Option<&Value>) -> (Vec<String>, Vec<String>) {
        (
            dock_command_bindings(
                overrides,
                &["composer.shell.up", "composer_shell_up"],
                &["up", "k"],
            ),
            dock_command_bindings(
                overrides,
                &["composer.shell.down", "composer_shell_down"],
                &["down", "j"],
            ),
        )
    }

    /// Live shell output/kill table from the same merged config document.
    #[must_use]
    pub fn shell_shortcuts(overrides: Option<&Value>) -> crate::native_shell::ShellShortcuts {
        let select = dock_command_bindings(
            overrides,
            &["composer.shell.select", "composer_shell_select"],
            &["return"],
        );
        let kill = dock_command_bindings(
            overrides,
            &["composer.shell.kill", "composer_shell_kill"],
            &["ctrl+d"],
        );
        crate::native_shell::ShellShortcuts {
            select: select.first().cloned(),
            kill: kill.first().cloned(),
        }
    }

    /// Read one client-local terminal selection, migrating the old bare
    /// namespace in memory. No daemon request is made.
    pub fn load_terminal_selection(
        state_path: &Path,
        session_id: &str,
    ) -> Result<Option<String>, String> {
        if session_id.is_empty()
            || session_id.len() > 128
            || session_id.chars().any(char::is_control)
        {
            return Err("invalid terminal selection session".into());
        }
        let state = read_state(state_path)?;
        let mut sessions = terminal_selection_sessions(&state);
        Ok(sessions
            .remove(session_id)
            .or_else(|| sessions.remove("*legacy*"))
            .and_then(|terminal| {
                opencode_rk_contracts::TerminalId::parse(&terminal)
                    .ok()
                    .map(|terminal| terminal.to_string())
            }))
    }

    /// CAS-update one session's client-local selection under an owner-only
    /// interprocess lock. Concurrent updates to different sessions merge;
    /// unrelated KV keys and the upstream namespace survive every write.
    pub fn persist_terminal_selection(
        state_path: &Path,
        session_id: &str,
        terminal_id: Option<&str>,
    ) -> Result<(), String> {
        if session_id.is_empty()
            || session_id.len() > 128
            || session_id.chars().any(char::is_control)
        {
            return Err("invalid terminal selection session".into());
        }
        let terminal_id = terminal_id
            .map(opencode_rk_contracts::TerminalId::parse)
            .transpose()
            .map_err(|_| "invalid terminal selection id".to_owned())?
            .map(|terminal| terminal.to_string());
        mutate_state(state_path, |state| {
            let mut sessions = terminal_selection_sessions(state);
            if let Some(legacy) = sessions.remove("*legacy*") {
                sessions.entry(session_id.to_owned()).or_insert(legacy);
            }
            if let Some(terminal) = terminal_id {
                if sessions.len() >= MAX_TERMINAL_SELECTION_SESSIONS
                    && !sessions.contains_key(session_id)
                {
                    return Err("terminal selection session bound reached".into());
                }
                sessions.insert(session_id.to_owned(), terminal);
            } else {
                sessions.remove(session_id);
                sessions.remove("*legacy*");
            }
            let value = Value::Object(
                sessions
                    .into_iter()
                    .map(|(session, terminal)| (session, Value::String(terminal)))
                    .collect(),
            );
            state.insert(
                TERMINAL_SELECTION_KEY.into(),
                serde_json::json!({"sessions": value}),
            );
            for key in LEGACY_TERMINAL_SELECTION_KEYS {
                state.remove(key);
            }
            Ok(())
        })
    }

    pub fn markdown_mode(cli_path: Option<&Path>, inline: Option<&str>) -> (Option<String>, Vec<String>) {
        fn apply(text: &str, selected: &mut Option<String>, diagnostics: &mut Vec<String>, label: &str) {
            if text.len() > MAX_CONFIG_BYTES { diagnostics.push(format!("{label} configuration exceeds size limit")); return; }
            let clean = match strip_jsonc(text) { Ok(clean) => clean, Err(_) => { diagnostics.push(format!("invalid {label} configuration")); return; } };
            let value = match serde_json::from_str::<Value>(&clean) {
                Ok(value) => value,
                Err(_) => { diagnostics.push(format!("invalid {label} configuration")); return; }
            };
            match value.get("session").and_then(|session| session.get("markdown")) {
                Some(Value::String(mode)) if mode == "source" || mode == "rendered" => *selected = Some(mode.clone()),
                Some(_) => diagnostics.push("invalid session.markdown value".to_owned()),
                None => {}
            }
        }
        let mut selected = None; let mut diagnostics = Vec::new();
        if let Some(path) = cli_path { let mut budget = crate::native_ui_budget::ReadBudget::default(); match budget.read(path, MAX_CONFIG_BYTES, "CLI config") { Ok(Some(text)) => apply(&text, &mut selected, &mut diagnostics, "disk CLI"), Ok(None) => {}, Err(_) => diagnostics.push("unable to read bounded global CLI configuration".into()) } }
        if let Some(text) = inline { apply(text, &mut selected, &mut diagnostics, "inline CLI"); }
        (selected, diagnostics)
    }

    /// Resolve the live transcript settings consumed by the session route.
    /// Disk CLI config applies first; inline CLI config overrides it.
    pub fn session_transcript_options(
        cli_path: Option<&Path>,
        inline: Option<&str>,
    ) -> (
        crate::native_message_rows::Verbosity,
        crate::native_message_rows::Grouping,
        crate::native_message_rows::ThinkingMode,
        Vec<String>,
    ) {
        use crate::native_message_rows::{Grouping, ThinkingMode, Verbosity};
        fn apply(
            text: &str,
            verbosity: &mut Verbosity,
            grouping: &mut Grouping,
            thinking: &mut ThinkingMode,
            diagnostics: &mut Vec<String>,
            label: &str,
        ) {
            if text.len() > MAX_CONFIG_BYTES {
                diagnostics.push(format!("{label} configuration exceeds size limit"));
                return;
            }
            let clean = match strip_jsonc(text) {
                Ok(clean) => clean,
                Err(_) => {
                    diagnostics.push(format!("invalid {label} configuration"));
                    return;
                }
            };
            let value = match serde_json::from_str::<Value>(&clean) {
                Ok(value) => value,
                Err(_) => {
                    diagnostics.push(format!("invalid {label} configuration"));
                    return;
                }
            };
            let Some(session) = value.get("session") else { return };
            if let Some(value) = session.get("verbosity") {
                match value.as_str() {
                    Some("low") => *verbosity = Verbosity::Low,
                    Some("medium") => *verbosity = Verbosity::Medium,
                    Some("high") => *verbosity = Verbosity::High,
                    _ => diagnostics.push("invalid session.verbosity value".into()),
                }
            }
            if let Some(value) = session.get("grouping") {
                match value.as_str() {
                    Some("auto") => *grouping = Grouping::Auto,
                    Some("none") => *grouping = Grouping::None,
                    _ => diagnostics.push("invalid session.grouping value".into()),
                }
            }
            if let Some(value) = session.get("thinking") {
                match value.as_str() {
                    Some("hide") => *thinking = ThinkingMode::Hide,
                    Some("show") => *thinking = ThinkingMode::Show,
                    _ => diagnostics.push("invalid session.thinking value".into()),
                }
            }
        }
        let mut verbosity = Verbosity::Medium;
        let mut grouping = Grouping::Auto;
        let mut thinking = ThinkingMode::Hide;
        let mut diagnostics = Vec::new();
        if let Some(path) = cli_path {
            let mut budget = crate::native_ui_budget::ReadBudget::default();
            match budget.read(path, MAX_CONFIG_BYTES, "CLI config") {
                Ok(Some(text)) => apply(&text, &mut verbosity, &mut grouping, &mut thinking, &mut diagnostics, "disk CLI"),
                Ok(None) => {}
                Err(_) => diagnostics.push("unable to read bounded global CLI configuration".into()),
            }
        }
        if let Some(text) = inline {
            apply(text, &mut verbosity, &mut grouping, &mut thinking, &mut diagnostics, "inline CLI");
        }
        (verbosity, grouping, thinking, diagnostics)
    }

    /// `config.session.scrollbar` (`routes/session/index.tsx:243`). Upstream
    /// defaults to `false`; an explicit non-boolean is reported as the same
    /// bounded diagnostic style used for the other session settings.
    pub fn session_scrollbar(cli_path: Option<&Path>, inline: Option<&str>) -> (bool, Vec<String>) {
        fn apply(text: &str, selected: &mut bool, diagnostics: &mut Vec<String>, label: &str) {
            if text.len() > MAX_CONFIG_BYTES { diagnostics.push(format!("{label} configuration exceeds size limit")); return; }
            let clean = match strip_jsonc(text) { Ok(clean) => clean, Err(_) => { diagnostics.push(format!("invalid {label} configuration")); return; } };
            let value = match serde_json::from_str::<Value>(&clean) {
                Ok(value) => value,
                Err(_) => { diagnostics.push(format!("invalid {label} configuration")); return; }
            };
            match value.get("session").and_then(|session| session.get("scrollbar")) {
                Some(Value::Bool(shown)) => *selected = *shown,
                Some(_) => diagnostics.push("invalid session.scrollbar value".to_owned()),
                None => {}
            }
        }
        let mut selected = false;
        let mut diagnostics = Vec::new();
        if let Some(path) = cli_path { let mut budget = crate::native_ui_budget::ReadBudget::default(); match budget.read(path, MAX_CONFIG_BYTES, "CLI config") { Ok(Some(text)) => apply(&text, &mut selected, &mut diagnostics, "disk CLI"), Ok(None) => {}, Err(_) => diagnostics.push("unable to read bounded global CLI configuration".into()) } }
        if let Some(text) = inline { apply(text, &mut selected, &mut diagnostics, "inline CLI"); }
        (selected, diagnostics)
    }

    /// `config.session.tps` (`config/index.tsx:171,328`, consumed at
    /// `routes/session/index.tsx:2061`). Upstream defaults to `true`; an
    /// explicit non-boolean is reported as a bounded diagnostic.
    pub fn session_tps(cli_path: Option<&Path>, inline: Option<&str>) -> (bool, Vec<String>) {
        fn apply(text: &str, selected: &mut bool, diagnostics: &mut Vec<String>, label: &str) {
            if text.len() > MAX_CONFIG_BYTES { diagnostics.push(format!("{label} configuration exceeds size limit")); return; }
            let clean = match strip_jsonc(text) { Ok(clean) => clean, Err(_) => { diagnostics.push(format!("invalid {label} configuration")); return; } };
            let value = match serde_json::from_str::<Value>(&clean) {
                Ok(value) => value,
                Err(_) => { diagnostics.push(format!("invalid {label} configuration")); return; }
            };
            match value.get("session").and_then(|session| session.get("tps")) {
                Some(Value::Bool(enabled)) => *selected = *enabled,
                Some(_) => diagnostics.push("invalid session.tps value".to_owned()),
                None => {}
            }
        }
        let mut selected = true;
        let mut diagnostics = Vec::new();
        if let Some(path) = cli_path { let mut budget = crate::native_ui_budget::ReadBudget::default(); match budget.read(path, MAX_CONFIG_BYTES, "CLI config") { Ok(Some(text)) => apply(&text, &mut selected, &mut diagnostics, "disk CLI"), Ok(None) => {}, Err(_) => diagnostics.push("unable to read bounded global CLI configuration".into()) } }
        if let Some(text) = inline { apply(text, &mut selected, &mut diagnostics, "inline CLI"); }
        (selected, diagnostics)
    }

    /// `config.prompt.image_preview` (`config/index.tsx:147`, consumed at
    /// `component/prompt/index.tsx:1699`). Upstream defaults to `true`; an
    /// explicit non-boolean is reported as a bounded diagnostic.
    pub fn prompt_image_preview(cli_path: Option<&Path>, inline: Option<&str>) -> (bool, Vec<String>) {
        fn apply(text: &str, selected: &mut bool, diagnostics: &mut Vec<String>, label: &str) {
            if text.len() > MAX_CONFIG_BYTES { diagnostics.push(format!("{label} configuration exceeds size limit")); return; }
            let clean = match strip_jsonc(text) { Ok(clean) => clean, Err(_) => { diagnostics.push(format!("invalid {label} configuration")); return; } };
            let value = match serde_json::from_str::<Value>(&clean) {
                Ok(value) => value,
                Err(_) => { diagnostics.push(format!("invalid {label} configuration")); return; }
            };
            match value.get("prompt").and_then(|prompt| prompt.get("image_preview")) {
                Some(Value::Bool(enabled)) => *selected = *enabled,
                Some(_) => diagnostics.push("invalid prompt.image_preview value".to_owned()),
                None => {}
            }
        }
        let mut selected = true;
        let mut diagnostics = Vec::new();
        if let Some(path) = cli_path { let mut budget = crate::native_ui_budget::ReadBudget::default(); match budget.read(path, MAX_CONFIG_BYTES, "CLI config") { Ok(Some(text)) => apply(&text, &mut selected, &mut diagnostics, "disk CLI"), Ok(None) => {}, Err(_) => diagnostics.push("unable to read bounded global CLI configuration".into()) } }
        if let Some(text) = inline { apply(text, &mut selected, &mut diagnostics, "inline CLI"); }
        (selected, diagnostics)
    }

    /// `config.diffs.view` (`config/index.tsx:126`). Upstream defaults to
    /// `auto`; disk config applies first and inline config overrides it.
    pub fn diffs_view(
        cli_path: Option<&Path>,
        inline: Option<&str>,
    ) -> (crate::native_diff_view::DiffViewPreference, Vec<String>) {
        fn apply(
            text: &str,
            selected: &mut crate::native_diff_view::DiffViewPreference,
            diagnostics: &mut Vec<String>,
            label: &str,
        ) {
            if text.len() > MAX_CONFIG_BYTES {
                diagnostics.push(format!("{label} configuration exceeds size limit"));
                return;
            }
            let clean = match strip_jsonc(text) {
                Ok(clean) => clean,
                Err(_) => {
                    diagnostics.push(format!("invalid {label} configuration"));
                    return;
                }
            };
            let value = match serde_json::from_str::<Value>(&clean) {
                Ok(value) => value,
                Err(_) => {
                    diagnostics.push(format!("invalid {label} configuration"));
                    return;
                }
            };
            match value.get("diffs").and_then(|diffs| diffs.get("view")) {
                Some(Value::String(view)) => match view.as_str() {
                    "auto" => *selected = crate::native_diff_view::DiffViewPreference::Auto,
                    "split" => *selected = crate::native_diff_view::DiffViewPreference::Split,
                    "unified" => *selected = crate::native_diff_view::DiffViewPreference::Unified,
                    _ => diagnostics.push("invalid diffs.view value".to_owned()),
                },
                Some(_) => diagnostics.push("invalid diffs.view value".to_owned()),
                None => {}
            }
        }
        let mut selected = crate::native_diff_view::DiffViewPreference::Auto;
        let mut diagnostics = Vec::new();
        if let Some(path) = cli_path {
            let mut budget = crate::native_ui_budget::ReadBudget::default();
            match budget.read(path, MAX_CONFIG_BYTES, "CLI config") {
                Ok(Some(text)) => apply(&text, &mut selected, &mut diagnostics, "disk CLI"),
                Ok(None) => {}
                Err(_) => diagnostics.push("unable to read bounded global CLI configuration".into()),
            }
        }
        if let Some(text) = inline {
            apply(text, &mut selected, &mut diagnostics, "inline CLI");
        }
        (selected, diagnostics)
    }
    /// Load the V2 global/inline CLI theme. The inline document overlays the
    /// global document, matching upstream CLI config merge semantics. Legacy
    /// `tui.json`/kv theme remains the caller's lower-precedence fallback.
    pub fn cli_theme(
        cli_path: Option<&Path>,
        inline: Option<&str>,
    ) -> (Option<(String, String)>, Vec<String>) {
        let mut merged: Option<(Option<String>, Option<String>)> = None;
        let mut diagnostics = Vec::new();
        if let Some(path) = cli_path {
            let mut budget = crate::native_ui_budget::ReadBudget::default();
            match budget.read(path, MAX_CONFIG_BYTES, "CLI config") {
                Ok(Some(text)) => match parse_cli_theme(&text) {
                    Ok(value) => merge_cli_theme(&mut merged, value),
                    Err(error) => diagnostics.push(error),
                },
                Ok(None) => {}
                Err(_) => diagnostics.push("unable to read bounded global CLI configuration".into()),
            }
        }
        if let Some(text) = inline.filter(|text| !text.is_empty()) {
            if text.len() > MAX_CONFIG_BYTES {
                diagnostics.push("inline CLI configuration exceeds size limit".into());
            } else {
                match parse_cli_theme(text) {
                Ok(value) => merge_cli_theme(&mut merged, value),
                    Err(error) => diagnostics.push(error),
                }
            }
        }
        let selected = merged.and_then(|(name, mode)| {
            Some((name.unwrap_or_else(|| "opencode".into()), mode.unwrap_or_else(|| "system".into())))
        });
        // THEME-13: CLI/inline `theme.mode == "system"` is one of the two
        // facts the main loop ORs into its system selection. Register it
        // (production only) so the built-in resolver paints the cached palette
        // on the first frame. Production-only so pre-existing unit tests stay
        // deterministic.
        #[cfg(not(test))]
        {
            if selected.as_ref().is_some_and(|(_, mode)| mode == "system") {
                set_system_theme_active(true);
            }
        }
        (selected, diagnostics)
    }

    /// THEME-10: resolve the live "new-designs" experiment flag
    /// (`config/index.tsx:383-386` `useNewDesigns()`, i.e. the root
    /// `experimental["new-designs"]` boolean of the CLI config). Disk config
    /// applies first, an inline override second, and the last valid value wins.
    /// This is the exact document the TUI context's `useConfig().data` resolves
    /// (`packages/cli/src/config/config.ts:29-31,68-83`), so it gates the
    /// temporary `opencode2` theme source precisely as upstream does.
    pub fn new_designs_enabled(cli_path: Option<&Path>, inline: Option<&str>) -> bool {
        fn read<F: FnOnce(&Value) -> bool>(text: &str, get: F) -> Option<bool> {
            let value: Value = serde_json::from_str(&strip_jsonc(text).ok()?).ok()?;
            Some(get(&value))
        }
        let mut selected: Option<bool> = None;
        if let Some(path) = cli_path {
            let mut budget = crate::native_ui_budget::ReadBudget::default();
            if let Ok(Some(text)) = budget.read(path, MAX_CONFIG_BYTES, "CLI config") {
                if let Some(value) =
                    read(&text, crate::native_theme_runtime::config_new_designs)
                {
                    selected = Some(value);
                }
            }
        }
        if let Some(text) = inline.filter(|text| !text.is_empty() && text.len() <= MAX_CONFIG_BYTES)
        {
            if let Some(value) = read(text, crate::native_theme_runtime::config_new_designs) {
                selected = Some(value);
            }
        }
        selected.unwrap_or(false)
    }

    /// DIALOG-16: the number of root `experimental` entries in the CLI config,
    /// the live source for the experiments picker (`config/index.tsx`). Disk
    /// config applies first, an inline override second; the last document that
    /// carries an `experimental` object wins. An absent map counts as zero.
    pub fn experimental_count(cli_path: Option<&Path>, inline: Option<&str>) -> usize {
        fn read(text: &str) -> Option<usize> {
            let value: Value = serde_json::from_str(&strip_jsonc(text).ok()?).ok()?;
            value
                .get("experimental")
                .and_then(Value::as_object)
                .map(serde_json::Map::len)
        }
        let mut selected: Option<usize> = None;
        if let Some(path) = cli_path {
            let mut budget = crate::native_ui_budget::ReadBudget::default();
            if let Ok(Some(text)) = budget.read(path, MAX_CONFIG_BYTES, "CLI config") {
                if let Some(value) = read(&text) {
                    selected = Some(value);
                }
            }
        }
        if let Some(text) = inline.filter(|text| !text.is_empty() && text.len() <= MAX_CONFIG_BYTES)
        {
            if let Some(value) = read(text) {
                selected = Some(value);
            }
        }
        selected.unwrap_or(0)
    }

    /// TAB-04: resolve pinned upstream `tabs.indicators` (`config/index.tsx:199`,
    /// default `"status"` at `:336`; `session-tabs.tsx:525`). Disk config
    /// applies first, an inline override second, and the last document that
    /// actually carries the key wins — a document that omits it does not clobber
    /// a lower-precedence value.
    pub fn tab_indicators(
        cli_path: Option<&Path>,
        inline: Option<&str>,
    ) -> crate::native_tabs::TabIndicators {
        let mut selected: Option<crate::native_tabs::TabIndicators> = None;
        if let Some(path) = cli_path {
            let mut budget = crate::native_ui_budget::ReadBudget::default();
            if let Ok(Some(text)) = budget.read(path, MAX_CONFIG_BYTES, "CLI config") {
                if let Some(value) = parse_cli_tab_indicators(&text) {
                    selected = Some(value);
                }
            }
        }
        if let Some(text) = inline.filter(|text| !text.is_empty() && text.len() <= MAX_CONFIG_BYTES)
        {
            if let Some(value) = parse_cli_tab_indicators(text) {
                selected = Some(value);
            }
        }
        selected.unwrap_or(crate::native_tabs::TabIndicators::Status)
    }

    pub fn tab_orientation(
        cli_path: Option<&Path>,
        inline: Option<&str>,
    ) -> (crate::native_navigation::TabOrientation, Vec<String>) {
        let mut orientation = crate::native_navigation::TabOrientation::Horizontal;
        let mut diagnostics = Vec::new();
        if let Some(path) = cli_path {
            let mut budget = crate::native_ui_budget::ReadBudget::default();
            match budget.read(path, MAX_CONFIG_BYTES, "CLI config") {
                Ok(Some(text)) => match parse_cli_tab_orientation(&text) {
                    Ok(Some(layout)) => orientation = layout,
                    Ok(None) => {}
                    Err(()) => diagnostics.push("invalid global CLI tab configuration".into()),
                },
                Ok(None) => {}
                Err(_) => diagnostics.push("unable to read bounded global CLI configuration".into()),
            }
        }
        if let Some(text) = inline.filter(|text| !text.is_empty()) {
            match parse_cli_tab_orientation(text) {
                Ok(Some(layout)) => orientation = layout,
                Ok(None) => {}
                Err(()) => diagnostics.push("invalid or oversized inline CLI tab configuration".into()),
            }
        }
        (orientation, diagnostics)
    }

    /// Resolve pinned upstream `tabs.scope` (`config/index.tsx:193-195`, default
    /// `cwd` at `:334`). Disk config applies first, an inline override second;
    /// the last valid value wins and an invalid value only adds a diagnostic.
    pub fn tab_scope<'a>(
        cli_path: Option<&Path>,
        inline: Option<&str>,
        cwd: &'a str,
    ) -> (TabPersistenceScope<'a>, Vec<String>) {
        let mut global = false;
        let mut diagnostics = Vec::new();
        if let Some(path) = cli_path {
            let mut budget = crate::native_ui_budget::ReadBudget::default();
            match budget.read(path, MAX_CONFIG_BYTES, "CLI config") {
                Ok(Some(text)) => match parse_cli_tab_scope(&text) {
                    Ok(Some(value)) => global = value,
                    Ok(None) => {}
                    Err(()) => diagnostics.push("invalid global CLI tab scope configuration".into()),
                },
                Ok(None) => {}
                Err(_) => diagnostics.push("unable to read bounded global CLI configuration".into()),
            }
        }
        if let Some(text) = inline.filter(|text| !text.is_empty()) {
            match parse_cli_tab_scope(text) {
                Ok(Some(value)) => global = value,
                Ok(None) => {}
                Err(()) => diagnostics.push("invalid or oversized inline CLI tab scope configuration".into()),
            }
        }
        (
            if global {
                TabPersistenceScope::Global
            } else {
                TabPersistenceScope::Cwd(cwd)
            },
            diagnostics,
        )
    }

    pub fn appearance(state_path: &Path) -> Result<crate::native_box_style::BoxAppearance, String> {
        let state = read_state(state_path)?;
        state
            .get("box_appearance")
            .cloned()
            .map(|value| {
                serde_json::from_value(value)
                    .map_err(|error| format!("invalid box appearance: {error}"))
            })
            .transpose()
            .map(|value| value.unwrap_or_default())
    }
    pub fn persist_appearance(
        state_path: &Path,
        appearance: &crate::native_box_style::BoxAppearance,
    ) -> Result<(), String> {
        appearance.validate()?;
        let value = serde_json::to_value(appearance).map_err(|error| error.to_string())?;
        update_state(state_path, "box_appearance", Some(value))
    }
    /// Load configs in increasing precedence (global first, project last) and
    /// then read OpenTUI state from the explicit `.../opencode/kv.json` path.
    /// Invalid files are skipped independently, matching upstream's last-good
    /// config merge behavior; diagnostics are returned for the caller to log.
    pub fn load(config_paths: &[PathBuf], state_path: &Path) -> Result<Self, String> {
        // THEME-13: every boot starts from a clean slate. Thread-local
        // registrations live for the whole process, so without this a second
        // `load` on the same thread could let a stale `system` flag consume a
        // previous boot's cached palette on a non-system boot.
        reset_boot_theme_state();
        crate::native_ui_budget::check_paths(config_paths)?;
        let mut budget = crate::native_ui_budget::ReadBudget::default();
        let mut prompt_width = None;
        let mut prompt_paste = None;
        let mut configured_theme = None;
        let mut cursor: Option<Value> = None;
        let mut terminal_copy: Option<String> = None;
        let mut animations: Option<bool> = None;
        let mut keybinds: Option<Value> = None;
        let mut diagnostics = Vec::new();
        for path in config_paths {
            let loaded = (|| -> Result<Option<(Option<PromptWidth>, Option<String>, Option<String>, Option<Value>, Option<String>, Option<bool>, Option<Value>)>, String> {
                let Some(text) = budget.read(path, MAX_CONFIG_BYTES, "TUI config")? else {
                    return Ok(None);
                };
                let mut value: Value = serde_json::from_str(&strip_jsonc(&text)?)
                    .map_err(|_| format!("invalid TUI config: {}", path.display()))?;
                if let Some(nested) = value.as_object_mut().and_then(|o| o.remove("tui")) {
                    if let Some(nested) = nested.as_object() {
                        let mut merged = nested.clone();
                        if let Some(outer) = value.as_object() {
                            merged.extend(outer.clone());
                        }
                        value = Value::Object(merged);
                    }
                }
                let Some(object) = value.as_object() else {
                    return Err(format!(
                        "TUI config root is not an object: {}",
                        path.display()
                    ));
                };
                let theme = object
                    .get("theme")
                    .map(|theme| {
                        theme
                            .as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| format!("invalid TUI config theme: {}", path.display()))
                    })
                    .transpose()?;
                let width = object
                    .get("prompt")
                    .map(|prompt| {
                        let prompt = prompt.as_object().ok_or_else(|| {
                            format!("invalid TUI config prompt: {}", path.display())
                        })?;
                        prompt
                            .get("max_width")
                            .map(|max_width| match max_width {
                                Value::String(s) if s == "auto" => Ok(PromptWidth::Auto),
                                Value::Number(n) => n
                                    .as_u64()
                                    .filter(|n| *n > 0 && *n <= u16::MAX as u64)
                                    .map(|n| PromptWidth::Fixed(n as u16))
                                    .ok_or_else(|| {
                                        format!("invalid prompt.max_width: {}", path.display())
                                    }),
                                _ => Err(format!("invalid prompt.max_width: {}", path.display())),
                            })
                            .transpose()
                    })
                    .transpose()?
                    .flatten();
                // `prompt.paste` (`config/index.tsx:144`). The same merged
                // `prompt` object that already carries `max_width`; only the
                // two literal values are accepted, everything else is a
                // malformed-config diagnostic exactly like `max_width`.
                let paste = object
                    .get("prompt")
                    .map(|prompt| {
                        let prompt = prompt.as_object().ok_or_else(|| {
                            format!("invalid TUI config prompt: {}", path.display())
                        })?;
                        prompt
                            .get("paste")
                            .map(|value| match value {
                                Value::String(s) if s == "compact" || s == "full" => {
                                    Ok(s.clone())
                                }
                                _ => Err(format!("invalid prompt.paste: {}", path.display())),
                            })
                            .transpose()
                    })
                    .transpose()?
                    .flatten();
                // `tui.cursor` (`config/index.tsx:60-67`). Stored raw so the
                // caller parses it with the theme runtime's `CursorConfig`
                // (validated there, THEME-14).
                let cursor = object.get("cursor").cloned();
                // THEME-16: `terminal.copy` (`"select"` | `"manual"`). Stored
                // raw like `cursor`; `TerminalCopy::from_config` resolves it
                // with the win32 default at the two selection-copy sites.
                let terminal_copy = object
                    .get("terminal")
                    .and_then(|terminal| terminal.get("copy"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                // TAB-23: raw `keybinds` overrides (`config/index.tsx:78`
                // `TuiKeybind.KeybindOverrides`). Raw like `cursor`;
                // per-entry validation happens in the
                // `native_navigation::tab_bindings` resolver.
                let keybinds = object.get("keybinds").cloned();
                // `tui.animations` (`config/index.tsx:250`). A non-boolean is a
                // malformed config value, matching the other typed keys.
                let animations = object
                    .get("animations")
                    .map(|value| {
                        value.as_bool().ok_or_else(|| {
                            format!("invalid TUI config animations: {}", path.display())
                        })
                    })
                    .transpose()?;
                Ok(Some((width, paste, theme, cursor, terminal_copy, animations, keybinds)))
            })();

            match loaded {
                Ok(Some((width, paste, theme, cursor_value, terminal_copy_value, animations_value, keybinds_value))) => {
                    if let Some(width) = width {
                        prompt_width = Some(width);
                    }
                    if paste.is_some() {
                        prompt_paste = paste;
                    }
                    if let Some(theme) = theme {
                        configured_theme = Some(theme);
                    }
                    if cursor_value.is_some() {
                        cursor = cursor_value;
                    }
                    if terminal_copy_value.is_some() {
                        terminal_copy = terminal_copy_value;
                    }
                    if animations_value.is_some() {
                        animations = animations_value;
                    }
                    if keybinds_value.is_some() {
                        keybinds = keybinds_value;
                    }
                }
                Ok(None) => {}
                Err(error) => diagnostics.push(error),
            }
        }

        let state = match read_state(state_path) {
            Ok(state) => state,
            Err(error) => {
                diagnostics.push(error);
                Map::new()
            }
        };
        // THEME-13: stage this boot's first-paint cache from the same state
        // object. `theme_mode == "system"` here is one of the two facts the
        // main loop ORs into its system selection (the other is the CLI
        // selection registered by `cli_theme`). The call site stays
        // production-only so pre-existing unit tests never inherit a
        // first-paint cache; the staging logic itself is always compiled and
        // exercised directly by [`Self::stage_boot_system_theme`] tests.
        #[cfg(not(test))]
        {
            let stored_mode = state
                .get("theme_mode")
                .and_then(Value::as_str)
                .map(str::to_owned);
            Self::stage_boot_system_theme(state_path, stored_mode.as_deref());
        }
        // DIALOG-13: the picker's persisted scope, read from the exact
        // upstream storage namespace and key shape `"session-list":
        // {"allProjects": bool}`. `None` when never written so the caller
        // keeps the config-derived `tabs.scope !== "cwd"` default.
        let session_all_projects = state
            .get("session-list")
            .and_then(Value::as_object)
            .and_then(|value| value.get("allProjects"))
            .and_then(Value::as_bool);
        let stored_theme = state
            .get("theme")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let sidebar_hidden = state.get("sidebar").and_then(Value::as_str) == Some("hide");
        // SIDE-12: default `false`, exactly upstream's `initial: { dismissed: false }`.
        let onboarding_dismissed = state
            .get("getting-started")
            .and_then(Value::as_object)
            .and_then(|value| value.get("dismissed"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // SIDE-09: persisted MCP disclosure. `None` when never stored, so the
        // view keeps the upstream `initial: { open: true }` default rather than
        // a fabricated collapse. Read from the plugin-namespaced object the
        // writer below produces: `{"plugin.opencode.sidebar.mcp.view": {"open": bool}}`.
        let mcp_sidebar_open = state
            .get(MCP_SIDEBAR_VIEW_KEY)
            .and_then(Value::as_object)
            .and_then(|value| value.get("open"))
            .and_then(Value::as_bool);
        Ok(Self {
            prompt_width,
            prompt_paste,
            theme: configured_theme.or(stored_theme),
            sidebar_hidden,
            mcp_sidebar_open,
            theme_mode: state
                .get("theme_mode")
                .and_then(Value::as_str)
                .map(str::to_owned),
            theme_mode_lock: state
                .get("theme_mode_lock")
                .and_then(Value::as_str)
                .map(str::to_owned),
            vertical_tabs_width: state.get("layout").and_then(Value::as_object)
                .and_then(|layout| layout.get("verticalTabsWidth"))
                .and_then(Value::as_u64)
                .map(|width| width.clamp(5, 72) as u16),
            onboarding_dismissed,
            cursor,
            terminal_copy,
            animations,
            session_all_projects,
            keybinds,
            diagnostics,
        })
    }

    /// Persist the exact upstream sidebar value (`hide` or `auto`) in `kv.json`.
    pub fn persist_sidebar(state_path: &Path, hidden: bool) -> Result<(), String> {
        update_state(
            state_path,
            "sidebar",
            Some(Value::String(if hidden { "hide" } else { "auto" }.into())),
        )
    }

    /// DIALOG-13: persist the session picker's scope under the exact upstream
    /// storage namespace and value shape (`dialog-session-list.tsx:42-46,224-230`
    /// `updatePrefs((draft) => { draft.allProjects = !draft.allProjects })`
    /// over `storage.store("session-list", { initial: { allProjects: ... } })`):
    /// `"session-list": {"allProjects": bool}`. Writes only that key, so every
    /// unrelated KV entry (tabs, theme, sidebar, plugin namespaces) survives.
    pub fn persist_session_scope(state_path: &Path, all_projects: bool) -> Result<(), String> {
        update_state(
            state_path,
            "session-list",
            Some(serde_json::json!({ "allProjects": all_projects })),
        )
    }

    /// SIDE-09: persist the MCP sidebar disclosure under the exact upstream
    /// plugin-namespaced key and value shape
    /// (`sidebar/mcp.tsx:6/25-31` `updateView((draft) => { draft.open = !draft.open })`
    /// over `storage.store("view", { initial: { open: true } })`, namespaced by
    /// `plugin.${input.id}.${key}` at `plugin/api.tsx:201` with
    /// `id = "opencode.sidebar.mcp"` at `sidebar/mcp.tsx:96`): the entry
    /// `"plugin.opencode.sidebar.mcp.view": {"open": bool}`. Writes only that
    /// key, preserving every unrelated KV entry, so a `todo.tsx:7` collapse
    /// (its own namespace) is never clobbered and vice versa.
    pub fn persist_mcp_sidebar_open(state_path: &Path, open: bool) -> Result<(), String> {
        update_state(
            state_path,
            MCP_SIDEBAR_VIEW_KEY,
            Some(serde_json::json!({ "open": open })),
        )
    }

    /// SIDE-12: persist the getting-started dismissal under the exact upstream
    /// key and value shape (`footer.tsx:11-16` `storage.store("getting-started",
    /// { initial: { dismissed: false } })`): `"getting-started": {"dismissed":
    /// bool}`. Writes only that key, preserving every unrelated KV entry, and
    /// mirrors the atomic floored state path used by the other preferences.
    pub fn dismiss_onboarding(state_path: &Path, dismissed: bool) -> Result<(), String> {
        update_state(
            state_path,
            "getting-started",
            Some(serde_json::json!({ "dismissed": dismissed })),
        )
    }

    /// Persist an upstream theme selection (or `None` to clear it), preserving
    /// unrelated KV data. Theme validity remains the theme chooser's concern.
    pub fn persist_theme(state_path: &Path, theme: Option<&str>) -> Result<(), String> {
        update_state(
            state_path,
            "theme",
            theme.map(|s| Value::String(s.to_owned())),
        )
    }

    pub fn persist_theme_selection(
        state_path: &Path,
        theme: &str,
        mode: &str,
    ) -> Result<(), String> {
        if theme.is_empty()
            || theme.len() > 64
            || theme.chars().any(char::is_control)
            || !matches!(mode, "dark" | "light")
        {
            return Err("invalid theme selection".into());
        }
        mutate_state(state_path, |state| {
            state.insert("theme".into(), Value::String(theme.into()));
            state.insert("theme_mode".into(), Value::String(mode.into()));
            Ok(())
        })
    }

    /// THEME-13: the exact first-paint staging `load` performs once it has read
    /// the client state file: register that file for the shipped
    /// `cold_start(None, ..)` seam, stage the last usable palette for the
    /// `system` resolver, and record the persisted `theme_mode == "system"`
    /// fact. Always compiled (unlike the `load` call site) so the production
    /// boot sequence is exercised by tests. `set_system_theme_active` is an OR
    /// accumulator; [`reset_boot_theme_state`] clears it at the start of `load`.
    fn stage_boot_system_theme(state_path: &Path, stored_mode: Option<&str>) {
        set_active_state_path(state_path);
        set_boot_cached_palette(Self::cached_terminal_palette(state_path));
        if stored_mode == Some("system") {
            set_system_theme_active(true);
        }
    }

    /// THEME-13: read the last usable palette persisted next to `theme_mode`.
    /// An unusable or malformed value is treated as no cache (fail closed), so
    /// a corrupt/hostile state value never drives first paint.
    #[must_use]
    pub fn cached_terminal_palette(
        state_path: &Path,
    ) -> Option<crate::native_theme_runtime::TerminalPalette> {
        read_state(state_path)
            .ok()
            .and_then(|state| state.get(SYSTEM_TERMINAL_PALETTE_KEY).cloned())
            .and_then(|value| crate::native_theme_runtime::TerminalPalette::from_json(&value).ok())
            .filter(crate::native_theme_runtime::TerminalPalette::usable)
    }

    /// THEME-13: persist a usable palette next to `theme_mode`, preserving
    /// every unrelated KV key. The foreground/background/16-slot value is read
    /// back on the next cold start. Unusable palettes are refused.
    pub fn persist_terminal_palette(
        state_path: &Path,
        palette: &crate::native_theme_runtime::TerminalPalette,
    ) -> Result<(), String> {
        if !palette.usable() {
            return Err("unusable terminal palette".into());
        }
        // Always persist the full shape (foreground/background + 16 slots):
        // the shipping OSC 10/11 seam reports only the default colors, so
        // normalize here as well as in `SystemThemeState::palette_reply`.
        let full = palette.clone().padded_to_full();
        update_state(state_path, SYSTEM_TERMINAL_PALETTE_KEY, Some(full.to_json()))
    }

    /// THEME-13: build the `system` cold-start observer with an explicit
    /// `Some(cached)` so the first frame paints from the palette instead of
    /// waiting for the post-paint OSC reply. The state path is attached so a
    /// later `Usable` reply persists the next cache beside `theme_mode`.
    #[must_use]
    pub fn cold_start_system_theme(
        state_path: &Path,
        lock: Option<crate::native_theme_runtime::ThemeMode>,
        startup: crate::native_theme_runtime::ThemeMode,
    ) -> crate::native_theme_runtime::SystemThemeState {
        crate::native_theme_runtime::SystemThemeState::cold_start(
            Self::cached_terminal_palette(state_path),
            lock,
            startup,
        )
        .with_cache_path(state_path.to_path_buf())
    }

    /// THEME-13: the `system` theme to paint on the very first frame from a
    /// cached palette, with no OSC reply. `None` means the caller keeps the
    /// built-in `opencode` fallback until a reply arrives.
    #[must_use]
    pub fn boot_system_theme(
        state_path: &Path,
        startup: crate::native_theme_runtime::ThemeMode,
    ) -> Option<crate::native_theme_runtime::RuntimeTheme> {
        let cached = Self::cached_terminal_palette(state_path)?;
        let mode = cached.mode().unwrap_or(startup);
        let palette = cached.system_palette(mode)?;
        Some(crate::native_theme_runtime::RuntimeTheme::system(palette, mode))
    }

    pub fn persist_tab_orientation(
        cli_path: &Path,
        orientation: crate::native_navigation::TabOrientation,
    ) -> Result<(), String> {
        let location = StateLocation::open(cli_path, true)?.ok_or("CLI config parent unavailable")?;
        let mut state = location.read_with_limit(MAX_CONFIG_BYTES, true)?;
        let tabs = state.entry("tabs").or_insert_with(|| Value::Object(Map::new()));
        let tabs = tabs.as_object_mut().ok_or("CLI tabs configuration is not an object")?;
        tabs.insert("layout".into(), Value::String(match orientation {
            crate::native_navigation::TabOrientation::Horizontal => "horizontal",
            crate::native_navigation::TabOrientation::Vertical => "vertical",
        }.into()));
        location.write_with_limit(state, MAX_CONFIG_BYTES)
    }

    pub fn persist_vertical_tabs_width(state_path: &Path, width: u16) -> Result<(), String> {
        if !(5..=72).contains(&width) { return Err("invalid vertical tabs width".into()); }
        mutate_state(state_path, |state| {
            let layout = state.entry("layout").or_insert_with(|| Value::Object(Map::new()));
            if let Some(layout) = layout.as_object_mut() { layout.insert("verticalTabsWidth".into(), Value::from(width)); }
            Ok(())
        })
    }

    /// Load the persisted open-tab layout for `scope` from `state/tabs.json`.
    /// The on-disk shape mirrors upstream `context/session-tabs.tsx:72-102`
    /// (`{"cwd": {"<cwd>": {"tabs": [{"sessionID","title"}]}}}`); only order
    /// and titles are read back, and malformed rows are skipped rather than
    /// failing the whole restore.
    pub fn load_session_tabs<'a, S: Into<TabPersistenceScope<'a>>>(
        path: &Path,
        scope: S,
    ) -> Result<crate::native_navigation::PersistedTabs, String> {
        let scope = scope.into();
        use crate::native_navigation::{PersistedTabs, SessionRef};
        let Some(location) = StateLocation::open(path, false)? else {
            return Ok(PersistedTabs::default());
        };
        let state = location.read()?;
        let rows = match scope {
            TabPersistenceScope::Global => state.get("global"),
            TabPersistenceScope::Cwd(cwd) => state
                .get("cwd")
                .and_then(Value::as_object)
                .and_then(|scopes| scopes.get(cwd)),
        }
        .and_then(Value::as_object)
        .and_then(|entry| entry.get("tabs"))
        .and_then(Value::as_array);
        let Some(rows) = rows else {
            return Ok(PersistedTabs::default());
        };
        let mut persisted = PersistedTabs::default();
        for row in rows.iter().take(crate::native_navigation::MAX_TABS) {
            let Some(id) = row.get("sessionID").and_then(Value::as_str) else {
                continue;
            };
            if !Self::valid_tab_field(id, MAX_SESSION_ID_BYTES) {
                continue;
            }
            let session = SessionRef(id.to_owned());
            if persisted.order.iter().any(|open| *open == session) {
                continue;
            }
            persisted.order.push(session.clone());
            if let Some(title) = row.get("title").and_then(Value::as_str) {
                if Self::valid_tab_field(title, MAX_TAB_TITLE_BYTES) {
                    persisted.titles.push((session, title.to_owned()));
                }
            }
        }
        Ok(persisted)
    }

    /// Replace the persisted tab layout for `scope`, retaining other scopes
    /// up to `MAX_TAB_SCOPES`. Invalid entries are dropped at the boundary so
    /// the store can never grow without bound.
    pub fn persist_session_tabs<'a, S: Into<TabPersistenceScope<'a>>>(
        path: &Path,
        scope: S,
        persisted: &crate::native_navigation::PersistedTabs,
    ) -> Result<(), String> {
        let scope = scope.into();
        if let TabPersistenceScope::Cwd(cwd) = scope {
            if cwd.is_empty() || cwd.len() > 4096 || cwd.chars().any(char::is_control) {
                return Err("invalid tabs scope".into());
            }
        }
        let location = StateLocation::open(path, true)?.ok_or("tabs state parent unavailable")?;
        let mut state = location.read()?;
        let rows: Vec<Value> = persisted
            .order
            .iter()
            .take(crate::native_navigation::MAX_TABS)
            .filter(|session| Self::valid_tab_field(&session.0, MAX_SESSION_ID_BYTES))
            .map(|session| {
                let mut row = Map::new();
                row.insert("sessionID".into(), Value::String(session.0.clone()));
                if let Some((_, title)) = persisted
                    .titles
                    .iter()
                    .find(|(open, _)| open == session)
                    .filter(|(_, title)| Self::valid_tab_field(title, MAX_TAB_TITLE_BYTES))
                {
                    row.insert("title".into(), Value::String(title.clone()));
                }
                Value::Object(row)
            })
            .collect();
        let mut entry = Map::new();
        entry.insert("tabs".into(), Value::Array(rows));
        entry.insert("unread".into(), Value::Object(Map::new()));
        match scope {
            TabPersistenceScope::Global => {
                state.insert("global".into(), Value::Object(entry));
            }
            TabPersistenceScope::Cwd(cwd) => {
                let scopes = state.entry("cwd").or_insert_with(|| Value::Object(Map::new()));
                let scopes = scopes.as_object_mut().ok_or("tabs state cwd is not an object")?;
                while scopes.len() >= MAX_TAB_SCOPES && !scopes.contains_key(cwd) {
                    let Some(oldest) = scopes.keys().next().cloned() else {
                        break;
                    };
                    scopes.remove(&oldest);
                }
                scopes.insert(cwd.to_owned(), Value::Object(entry));
            }
        }
        location.write(state)
    }

    fn valid_tab_field(value: &str, limit: usize) -> bool {
        !value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
    }

}

pub(crate) fn read_bounded(
    path: &Path,
    limit: usize,
    label: &str,
) -> Result<Option<String>, String> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(format!("unable to inspect {label}: {}", path.display())),
        Ok(m) => m,
    };
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(format!(
            "{label} is not a bounded regular file: {}",
            path.display()
        ));
    }
    let file =
        File::open(path).map_err(|_| format!("unable to read {label}: {}", path.display()))?;
    let opened = file
        .metadata()
        .map_err(|_| format!("unable to inspect {label}: {}", path.display()))?;
    if !opened.is_file() || opened.dev() != meta.dev() || opened.ino() != meta.ino() {
        return Err(format!("{label} changed while opening: {}", path.display()));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| format!("unable to read {label}: {}", path.display()))?;
    if bytes.len() > limit {
        return Err(format!("{label} exceeds size limit: {}", path.display()));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| format!("{label} is not UTF-8: {}", path.display()))
}

fn read_state(path: &Path) -> Result<Map<String, Value>, String> {
    match StateLocation::open(path, false)? {
        Some(location) => location.read(),
        None => Ok(Map::new()),
    }
}

fn update_state(path: &Path, key: &str, value: Option<Value>) -> Result<(), String> {
    mutate_state(path, |state| {
        if let Some(value) = value {
            state.insert(key.to_owned(), value);
        } else {
            state.remove(key);
        }
        Ok(())
    })
}

fn mutate_state(
    path: &Path,
    change: impl FnOnce(&mut Map<String, Value>) -> Result<(), String>,
) -> Result<(), String> {
    let location = StateLocation::open(path, true)?.ok_or("TUI state parent unavailable")?;
    let mut state = location.read()?;
    change(&mut state)?;
    location.write(state)
}

/// All state access is relative to a retained no-follow directory descriptor.
/// A path replacement cannot redirect open/create/rename/unlink operations.
struct StateLocation {
    path: PathBuf,
    directory: File,
    name: std::ffi::OsString,
    original: Option<(u64, u64)>,
    _lock: Option<File>,
}

impl StateLocation {
    fn open(path: &Path, create: bool) -> Result<Option<Self>, String> {
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|_| "TUI state working directory unavailable")?
                .join(path)
        };
        // macOS exposes these system-owned aliases as symlinks. Rewrite only
        // their exact leading components; arbitrary caller symlinks still go
        // through the anchored NOFOLLOW walk below and are rejected.
        #[cfg(target_os = "macos")]
        let path = {
            let mut physical = path.clone();
            for (alias, target) in [("/var", "/private/var"), ("/tmp", "/private/tmp")] {
                if let Ok(relative) = path.strip_prefix(alias) {
                    physical = Path::new(target).join(relative);
                    break;
                }
            }
            physical
        };
        if path.as_os_str().len() > 32768 || path.components().count() > 128 {
            return Err("TUI state path exceeds bounds".into());
        }
        let name = path
            .file_name()
            .ok_or("invalid TUI state filename")?
            .to_owned();
        let parent = path.parent().ok_or("TUI state parent unavailable")?;
        let flags = rfs::OFlags::RDONLY
            | rfs::OFlags::DIRECTORY
            | rfs::OFlags::NOFOLLOW
            | rfs::OFlags::CLOEXEC;
        let mut directory = File::from(
            rfs::open("/", flags, rfs::Mode::empty())
                .map_err(|_| "unable to anchor TUI state directory")?,
        );
        for component in parent.components() {
            let component = match component {
                Component::RootDir | Component::CurDir => continue,
                Component::Normal(name) => name,
                _ => return Err("TUI state path traversal refused".into()),
            };
            let opened = match rfs::openat(&directory, component, flags, rfs::Mode::empty()) {
                Ok(fd) => fd,
                Err(rustix::io::Errno::NOENT) if create => {
                    match rfs::mkdirat(&directory, component, rfs::Mode::from_raw_mode(0o700)) {
                        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                        Err(_) => {
                            return Err("unable to create anchored TUI state directory".into());
                        }
                    }
                    rfs::openat(&directory, component, flags, rfs::Mode::empty())
                        .map_err(|_| "unsafe TUI state directory replacement")?
                }
                Err(rustix::io::Errno::NOENT) => return Ok(None),
                Err(_) => return Err("unsafe TUI state directory component".into()),
            };
            directory = File::from(opened);
        }
        let metadata = directory
            .metadata()
            .map_err(|_| "unable to inspect TUI state parent")?;
        if metadata.uid() != getuid().as_raw() || metadata.mode() & 0o022 != 0 {
            return Err("TUI state parent ownership or permissions refused".into());
        }
        let lock = if create {
            Some(Self::lock(&directory, &name)?)
        } else {
            None
        };
        let original = Self::identity(&directory, &name)?;
        Ok(Some(Self {
            path,
            directory,
            name,
            original,
            _lock: lock,
        }))
    }

    fn lock(directory: &File, name: &std::ffi::OsStr) -> Result<File, String> {
        let lock_name = std::ffi::OsString::from(format!(".{}.lock", name.to_string_lossy()));
        let file = File::from(
            rfs::openat(
                directory,
                &lock_name,
                rfs::OFlags::RDWR
                    | rfs::OFlags::CREATE
                    | rfs::OFlags::NOFOLLOW
                    | rfs::OFlags::CLOEXEC,
                rfs::Mode::from_raw_mode(0o600),
            )
            .map_err(|_| "unable to open anchored TUI state lock".to_owned())?,
        );
        let metadata = file
            .metadata()
            .map_err(|_| "unable to inspect anchored TUI state lock".to_owned())?;
        if !metadata.is_file()
            || metadata.nlink() != 1
            || metadata.uid() != getuid().as_raw()
            || metadata.mode() & 0o077 != 0
        {
            return Err("unsafe TUI state lock".into());
        }
        file.lock_exclusive()
            .map_err(|_| "unable to acquire TUI state lock".to_owned())?;
        Ok(file)
    }

    fn identity(directory: &File, name: &std::ffi::OsStr) -> Result<Option<(u64, u64)>, String> {
        match rfs::statat(directory, name, rfs::AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => Ok(None),
            Err(_) => Err("unable to inspect anchored TUI state".into()),
            Ok(stat) => {
                if rfs::FileType::from_raw_mode(stat.st_mode) != rfs::FileType::RegularFile
                    || stat.st_nlink != 1
                    || stat.st_uid != getuid().as_raw()
                {
                    return Err("unsafe TUI state destination".into());
                }
                Ok(Some((stat.st_dev as u64, stat.st_ino as u64)))
            }
        }
    }

    fn read(&self) -> Result<Map<String, Value>, String> {
        self.read_with_limit(MAX_STATE_BYTES, false)
    }

    fn read_with_limit(&self, limit: usize, jsonc: bool) -> Result<Map<String, Value>, String> {
        if self.original.is_none() { return Ok(Map::new()); }
        let file = File::from(rfs::openat(&self.directory, &self.name,
            rfs::OFlags::RDONLY | rfs::OFlags::NOFOLLOW | rfs::OFlags::NONBLOCK | rfs::OFlags::CLOEXEC,
            rfs::Mode::empty()).map_err(|_| "unable to open anchored state")?);
        let metadata = file.metadata().map_err(|_| "unable to inspect opened state")?;
        if !metadata.is_file() || metadata.nlink() != 1 || metadata.uid() != getuid().as_raw()
            || Some((metadata.dev(), metadata.ino())) != self.original || metadata.len() > limit as u64 {
            return Err("state changed or exceeds bounds".into());
        }
        let mut bytes = Vec::new();
        file.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(|_| "unable to read anchored state")?;
        if bytes.len() > limit { return Err("state exceeds bounds".into()); }
        if jsonc {
            let text = String::from_utf8(bytes).map_err(|_| "CLI configuration is not UTF-8")?;
            return parse_jsonc_value(&text)?.as_object().cloned().ok_or("CLI configuration root is not an object".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "invalid TUI state JSON".into())
    }

    fn validate(&self) -> Result<(), String> {
        let current = Self::open(&self.path, false)?.ok_or("TUI state parent disappeared")?;
        let current_meta = current
            .directory
            .metadata()
            .map_err(|_| "unable to inspect TUI state parent")?;
        let held_meta = self
            .directory
            .metadata()
            .map_err(|_| "unable to inspect anchored parent")?;
        if (current_meta.dev(), current_meta.ino()) != (held_meta.dev(), held_meta.ino())
            || current.original != self.original
        {
            return Err("TUI state destination changed".into());
        }
        Ok(())
    }

    fn create_temp(&self) -> Result<(String, File), String> {
        for _ in 0..16 {
            let temporary = format!(
                ".kv.json.{}.{}.tmp",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            );
            match rfs::openat(
                &self.directory,
                temporary.as_str(),
                rfs::OFlags::WRONLY
                    | rfs::OFlags::CREATE
                    | rfs::OFlags::EXCL
                    | rfs::OFlags::NOFOLLOW
                    | rfs::OFlags::CLOEXEC,
                rfs::Mode::from_raw_mode(0o600),
            ) {
                Ok(file) => return Ok((temporary, File::from(file))),
                Err(rustix::io::Errno::EXIST) => {
                    let stat = rfs::statat(&self.directory, temporary.as_str(), rfs::AtFlags::SYMLINK_NOFOLLOW)
                        .map_err(|_| "unable to inspect collided TUI state temp".to_owned())?;
                    if rfs::FileType::from_raw_mode(stat.st_mode) != rfs::FileType::RegularFile
                        || stat.st_nlink != 1
                        || stat.st_uid != getuid().as_raw()
                        || stat.st_mode & 0o077 != 0
                    {
                        return Err("unsafe TUI state temp collision".into());
                    }
                    rfs::unlinkat(&self.directory, temporary.as_str(), rfs::AtFlags::empty())
                        .map_err(|_| "unable to remove stale TUI state temp".to_owned())?;
                }
                Err(_) => return Err("unable to create private anchored TUI state".into()),
            }
        }
        Err("TUI state temp namespace exhausted".into())
    }

    fn write(&self, state: Map<String, Value>) -> Result<(), String> {
        self.write_with_limit(state, MAX_STATE_BYTES)
    }

    fn write_with_limit(&self, state: Map<String, Value>, limit: usize) -> Result<(), String> {
        let bytes = serde_json::to_vec(&state).map_err(|_| "unable to encode TUI state")?;
        if bytes.len() > limit {
            return Err("TUI state exceeds size limit".into());
        }
        self.validate()?;
        let (temporary, file) = self.create_temp()?;
        let mut file = file;
        let result = (|| {
            file.write_all(&bytes)
                .map_err(|_| "unable to write TUI state")?;
            file.sync_all().map_err(|_| "unable to sync TUI state")?;
            self.validate()?;
            rfs::renameat(
                &self.directory,
                temporary.as_str(),
                &self.directory,
                &self.name,
            )
            .map_err(|_| "unable to replace anchored TUI state")?;
            self.directory
                .sync_all()
                .map_err(|_| "unable to sync TUI state parent")?;
            Ok(())
        })();
        if result.is_err() {
            let _ = rfs::unlinkat(&self.directory, temporary.as_str(), rfs::AtFlags::empty());
        }
        result
    }
}

#[cfg(test)]
mod anchored_race_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let directory = std::env::temp_dir().canonicalize().unwrap().join(format!(
                "oc-ui-anchor-race-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&directory).unwrap();
            Self(directory)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn parent_replacement_after_anchor_does_not_redirect_or_commit() {
        let fixture = Fixture::new();
        let path = fixture.0.join("state/kv.json");
        UiPreferences::persist_sidebar(&path, false).unwrap();
        let location = StateLocation::open(&path, false).unwrap().unwrap();
        let mut value = location.read().unwrap();
        value.insert("sidebar".into(), Value::String("hide".into()));
        let original_bytes = fs::read(&path).unwrap();
        let held = fixture.0.join("held");
        fs::rename(path.parent().unwrap(), &held).unwrap();
        let outside = fixture.0.join("outside");
        fs::create_dir(&outside).unwrap();
        symlink(&outside, path.parent().unwrap()).unwrap();
        assert!(location.write(value).is_err());
        assert!(!outside.join("kv.json").exists());
        assert_eq!(fs::read(held.join("kv.json")).unwrap(), original_bytes);
    }

    #[test]
    fn appearance_roundtrip_preserves_other_preferences_and_per_box_override() {
        let fixture = Fixture::new();
        let path = fixture.0.join("kv.json");
        fs::write(
            &path,
            br#"{"sidebar":"hide","theme":"user-theme","unrelated":{"keep":42}}"#,
        )
        .unwrap();
        let mut style = crate::native_box_style::BoxAppearance::default();
        style.preset = crate::native_box_style::RadiusPreset::IosSquircle;
        style.overrides.insert(
            crate::native_box_style::BoxId::ChatComposer,
            crate::native_box_style::BoxOverride {
                radius: Some(17),
                preset: Some(crate::native_box_style::RadiusPreset::Custom),
                ..Default::default()
            },
        );
        UiPreferences::persist_appearance(&path, &style).unwrap();
        assert_eq!(UiPreferences::appearance(&path).unwrap(), style);
        let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["sidebar"], "hide");
        assert_eq!(saved["theme"], "user-theme");
        assert_eq!(saved["unrelated"]["keep"], 42);
    }
    #[test]
    fn invalid_appearance_never_replaces_good_preferences() {
        let fixture = Fixture::new();
        let path = fixture.0.join("kv.json");
        let bytes = br#"{"theme":"preserved"}"#;
        fs::write(&path, bytes).unwrap();
        let mut style = crate::native_box_style::BoxAppearance::default();
        style.radius = 51;
        assert!(UiPreferences::persist_appearance(&path, &style).is_err());
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn destination_replacement_after_anchor_does_not_touch_symlink_target() {
        let fixture = Fixture::new();
        let path = fixture.0.join("kv.json");
        UiPreferences::persist_sidebar(&path, false).unwrap();
        let location = StateLocation::open(&path, false).unwrap().unwrap();
        let value = location.read().unwrap();
        let target = fixture.0.join("outside.json");
        let bytes = br#"{"untouched":true}"#;
        fs::write(&target, bytes).unwrap();
        fs::remove_file(&path).unwrap();
        symlink(&target, &path).unwrap();
        assert!(location.write(value).is_err());
        assert_eq!(fs::read(&target).unwrap(), bytes);
        assert!(fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
    }
}

/// Strip JSONC comments and trailing commas without interpreting comment-like
/// characters inside JSON strings. `serde_json` remains the sole JSON parser.
/// Parse one OpenCode TUI JSON/JSONC document with the same bounded parser
/// used by preference loading. Callers must not use plain JSON parsing here.
pub(crate) fn parse_jsonc_value(input: &str) -> Result<Value, String> {
    let cleaned = strip_jsonc(input)?;
    serde_json::from_str(&cleaned).map_err(|_| "invalid JSONC configuration".into())
}

fn strip_jsonc(input: &str) -> Result<String, String> {
    let b = input.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let (mut i, mut string, mut escape) = (0, false, false);
    while i < b.len() {
        if string {
            out.push(b[i]);
            if escape {
                escape = false;
            } else if b[i] == b'\\' {
                escape = true;
            } else if b[i] == b'"' {
                string = false;
            }
            i += 1;
            continue;
        }
        if b[i] == b'"' {
            string = true;
            out.push(b[i]);
            i += 1;
            continue;
        }
        if b[i] == b'/' && b.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            let start = i;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 >= b.len() {
                return Err("unterminated JSONC comment".into());
            }
            // A comment is whitespace in JSONC; retain a separator even for
            // an empty block comment so `1/**/2` cannot become the token `12`.
            out.push(b' ');
            out.extend(
                b[start..i]
                    .iter()
                    .map(|c| if *c == b'\n' { b'\n' } else { b' ' }),
            );
            i += 2;
            continue;
        }
        if b[i] == b',' {
            let mut next = i + 1;
            loop {
                while next < b.len() && b[next].is_ascii_whitespace() {
                    next += 1;
                }
                if b.get(next..next + 2) == Some(b"//") {
                    next += 2;
                    while next < b.len() && b[next] != b'\n' {
                        next += 1;
                    }
                    continue;
                }
                if b.get(next..next + 2) == Some(b"/*") {
                    next += 2;
                    while next + 1 < b.len() && !(b[next] == b'*' && b[next + 1] == b'/') {
                        next += 1;
                    }
                    if next + 1 < b.len() {
                        next += 2;
                    }
                    continue;
                }
                break;
            }
            if matches!(b.get(next), Some(b'}' | b']')) {
                i += 1;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    if string {
        return Err("unterminated JSON string".into());
    }
    String::from_utf8(out).map_err(|_| "invalid UTF-8 in JSONC".into())
}

fn parse_cli_theme(text: &str) -> Result<Option<(Option<String>, Option<String>)>, String> {
    let text = strip_jsonc(text)?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| "invalid global CLI configuration".to_owned())?;
    let Some(object) = value.as_object() else {
        return Err("global CLI configuration root is not an object".into());
    };
    let Some(theme) = object.get("theme") else { return Ok(None) };
    let Some(theme) = theme.as_object() else {
        return Err("invalid CLI theme configuration: expected object".into());
    };
    let name = match theme.get("name") {
        None => None,
        Some(Value::String(name)) if !name.is_empty() && name.len() <= 64 && !name.chars().any(char::is_control) => Some(name.clone()),
        Some(_) => return Err("invalid CLI theme name".into()),
    };
    let mode = match theme.get("mode") {
        None => None,
        Some(Value::String(mode)) if matches!(mode.as_str(), "system" | "dark" | "light") => Some(mode.clone()),
        Some(_) => return Err("invalid CLI theme mode".into()),
    };
    Ok(Some((name, mode)))
}

fn merge_cli_theme(
    merged: &mut Option<(Option<String>, Option<String>)>,
    overlay: Option<(Option<String>, Option<String>)>,
) {
    let Some((name, mode)) = overlay else { return };
    let current = merged.get_or_insert((None, None));
    if name.is_some() { current.0 = name; }
    if mode.is_some() { current.1 = mode; }
}

fn parse_cli_tab_scope(text: &str) -> Result<Option<bool>, ()> {
    if text.len() > MAX_CONFIG_BYTES {
        return Err(());
    }
    let value: Value = serde_json::from_str(&strip_jsonc(text).map_err(|_| ())?).map_err(|_| ())?;
    let object = value.as_object().ok_or(())?;
    let Some(tabs) = object.get("tabs") else { return Ok(None) };
    let tabs = tabs.as_object().ok_or(())?;
    match tabs.get("scope") {
        None => Ok(None),
        Some(Value::String(scope)) if scope == "global" => Ok(Some(true)),
        Some(Value::String(scope)) if scope == "cwd" => Ok(Some(false)),
        Some(_) => Err(()),
    }
}

fn parse_cli_tab_indicators(text: &str) -> Option<crate::native_tabs::TabIndicators> {
    if text.len() > MAX_CONFIG_BYTES {
        return None;
    }
    let value: Value = serde_json::from_str(&strip_jsonc(text).ok()?).ok()?;
    if !crate::native_theme_runtime::config_tab_indicators_present(&value) {
        return None;
    }
    Some(crate::native_theme_runtime::config_tab_indicators(&value))
}

fn parse_cli_tab_orientation(text: &str) -> Result<Option<crate::native_navigation::TabOrientation>, ()> {
    if text.len() > MAX_CONFIG_BYTES {
        return Err(());
    }
    let value: Value = serde_json::from_str(&strip_jsonc(text).map_err(|_| ())?).map_err(|_| ())?;
    let object = value.as_object().ok_or(())?;
    let Some(tabs) = object.get("tabs") else { return Ok(None) };
    let tabs = tabs.as_object().ok_or(())?;
    match tabs.get("layout") {
        None => Ok(None),
        Some(Value::String(layout)) if layout == "horizontal" => Ok(Some(crate::native_navigation::TabOrientation::Horizontal)),
        Some(Value::String(layout)) if layout == "vertical" => Ok(Some(crate::native_navigation::TabOrientation::Vertical)),
        Some(_) => Err(()),
    }
}

#[cfg(test)]
mod cli_theme_tests {
    use super::*;

    #[test]
    fn v2_theme_reads_name_and_mode_without_rewriting_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        let original = r#"{"theme":{"name":"custom","mode":"light"},"keep":7}"#;
        fs::write(&path, original).unwrap();
        let (theme, diagnostics) = UiPreferences::cli_theme(Some(&path), None);
        assert_eq!(theme, Some(("custom".into(), "light".into())));
        assert!(diagnostics.is_empty());
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn inline_v2_theme_overlays_global_field_by_field() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"theme":{"name":"global","mode":"dark"}}"#).unwrap();
        assert_eq!(UiPreferences::cli_theme(Some(&path), Some(r#"{"theme":{"mode":"light"}}"#)).0,
            Some(("global".into(), "light".into())));
    }

    #[test]
    fn malformed_theme_type_is_diagnostic_and_valid_inline_can_win() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"theme":{"mode":7}}"#).unwrap();
        let (theme, diagnostics) = UiPreferences::cli_theme(Some(&path), Some(r#"{"theme":{"name":"inline","mode":"dark"}}"#));
        assert_eq!(theme, Some(("inline".into(), "dark".into())));
        assert_eq!(diagnostics.len(), 1);
        assert!(!diagnostics[0].contains("7"));
    }

    #[test]
    fn absent_name_or_mode_uses_v2_defaults() {
        assert_eq!(UiPreferences::cli_theme(None, Some(r#"{"theme":{}}"#)).0,
            Some(("opencode".into(), "system".into())));
    }


    #[test]
    fn inline_theme_at_limit_is_accepted_without_oversize_diagnostic() {
        let padding = " ".repeat(MAX_CONFIG_BYTES - r#"{"theme":{"mode":"light"}}"#.len());
        let inline = format!(r#"{{"theme":{{"mode":"light"}}}}{}"#, padding);
        assert_eq!(inline.len(), MAX_CONFIG_BYTES);
        let (theme, diagnostics) = UiPreferences::cli_theme(None, Some(&inline));
        assert_eq!(theme, Some(("opencode".into(), "light".into())));
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn oversized_inline_theme_preserves_valid_global_and_does_not_echo_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"theme":{"name":"global","mode":"dark"}}"#).unwrap();
        let secret = "DO_NOT_ECHO_THEME_VALUE";
        let inline = format!(r#"{{"theme":{{"name":"{}"}}}}{}"#, secret, " ".repeat(MAX_CONFIG_BYTES));
        let (theme, diagnostics) = UiPreferences::cli_theme(Some(&path), Some(&inline));
        assert_eq!(theme, Some(("global".into(), "dark".into())));
        assert_eq!(diagnostics, vec!["inline CLI configuration exceeds size limit"]);
        assert!(diagnostics.iter().all(|line| !line.contains(secret)));
    }

    #[test]
    fn inline_theme_below_limit_overlays_global_recursively() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"theme":{"name":"global","mode":"dark"}}"#).unwrap();
        let (theme, diagnostics) = UiPreferences::cli_theme(Some(&path), Some(r#"{"theme":{"mode":"light"}}"#));
        assert_eq!(theme, Some(("global".into(), "light".into())));
        assert!(diagnostics.is_empty());
    }
}

#[cfg(test)]
mod tab_config_tests {
    use super::*;
    use crate::native_navigation::TabOrientation;

    #[test]
    fn global_cli_layout_drives_navigation_orientation_without_rewriting_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        let original = "{ // keep this comment\n\"tabs\": {\"layout\": \"vertical\",}, \"unrelated\": 7 }\n";
        fs::write(&path, original).unwrap();
        let (orientation, diagnostics) = UiPreferences::tab_orientation(Some(&path), None);
        let mut navigation = crate::native_navigation::NavigationState::new();
        navigation.set_orientation(orientation);
        assert_eq!(navigation.orientation(), TabOrientation::Vertical);
        assert!(diagnostics.is_empty());
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn inline_layout_overrides_global_but_absent_inline_layout_preserves_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"tabs":{"layout":"vertical"}}"#).unwrap();
        assert_eq!(UiPreferences::tab_orientation(Some(&path), Some(r#"{"tabs":{"layout":"horizontal"}}"#)).0, TabOrientation::Horizontal);
        assert_eq!(UiPreferences::tab_orientation(Some(&path), Some(r#"{"tabs":{"mode":"on"},"mouse":true}"#)).0, TabOrientation::Vertical);
    }

    #[test]
    fn invalid_inline_keeps_valid_global_and_does_not_echo_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"tabs":{"layout":"vertical"}}"#).unwrap();
        for inline in [r#"{"tabs":{"layout":"FAKE_SECRET_LAYOUT"}}"#, r#"{"tabs":{"layout":42}}"#, r#"{"tabs":false}"#, "[1,2]", "not-json"] {
            let (orientation, diagnostics) = UiPreferences::tab_orientation(Some(&path), Some(inline));
            assert_eq!(orientation, TabOrientation::Vertical);
            assert_eq!(diagnostics.len(), 1);
            assert!(diagnostics.iter().all(|line| !line.contains("FAKE_SECRET_LAYOUT") && !line.contains("not-json")));
        }
    }

    #[test]
    fn absent_global_uses_horizontal_default_or_explicit_inline_without_home() {
        assert_eq!(UiPreferences::tab_orientation(None, None), (TabOrientation::Horizontal, Vec::new()));
        assert_eq!(UiPreferences::tab_orientation(None, Some("")), (TabOrientation::Horizontal, Vec::new()));
        assert_eq!(UiPreferences::tab_orientation(None, Some(r#"{"tabs":{"layout":"vertical"}}"#)), (TabOrientation::Vertical, Vec::new()));
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(UiPreferences::tab_orientation(Some(&dir.path().join("missing-cli.json")), None), (TabOrientation::Horizontal, Vec::new()));
    }

    #[test]
    fn invalid_global_does_not_prevent_valid_inline_or_leak_file_contents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, "FAKE_SECRET_INVALID_JSON").unwrap();
        let (orientation, diagnostics) = UiPreferences::tab_orientation(Some(&path), Some(r#"{"tabs":{"layout":"vertical"}}"#));
        assert_eq!(orientation, TabOrientation::Vertical);
        assert_eq!(diagnostics.len(), 1);
        assert!(!diagnostics[0].contains("FAKE_SECRET_INVALID_JSON"));
    }

    #[test]
    fn file_and_inline_config_are_bounded_independently() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        let oversized = " ".repeat(MAX_CONFIG_BYTES + 1);
        fs::write(&path, &oversized).unwrap();
        let (orientation, diagnostics) = UiPreferences::tab_orientation(Some(&path), Some(r#"{"tabs":{"layout":"vertical"}}"#));
        assert_eq!(orientation, TabOrientation::Vertical);
        assert_eq!(diagnostics.len(), 1);
        let (orientation, diagnostics) = UiPreferences::tab_orientation(None, Some(&oversized));
        assert_eq!(orientation, TabOrientation::Horizontal);
        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn tab_indicators_defaults_to_status_and_inline_overrides_global() {
        use crate::native_tabs::TabIndicators;
        assert_eq!(UiPreferences::tab_indicators(None, None), TabIndicators::Status);
        assert_eq!(UiPreferences::tab_indicators(None, Some("")), TabIndicators::Status);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"tabs":{"indicators":"numbers"}}"#).unwrap();
        assert_eq!(UiPreferences::tab_indicators(Some(&path), None), TabIndicators::Numbers);
        // An inline document that omits the key must not clobber the disk value.
        assert_eq!(
            UiPreferences::tab_indicators(Some(&path), Some(r#"{"tabs":{"mode":"on"}}"#)),
            TabIndicators::Numbers
        );
        assert_eq!(
            UiPreferences::tab_indicators(Some(&path), Some(r#"{"tabs":{"indicators":"status"}}"#)),
            TabIndicators::Status
        );
        // Invalid/oversized inline falls back to the disk value without leaking.
        assert_eq!(
            UiPreferences::tab_indicators(Some(&path), Some("not-json")),
            TabIndicators::Numbers
        );
    }
}

#[cfg(test)]
mod tab_persistence_tests {
    use super::*;
    use crate::native_navigation::{PersistedTabs, SessionRef};

    fn session(id: &str) -> SessionRef {
        SessionRef(id.to_owned())
    }

    #[test]
    fn tabs_roundtrip_per_scope_and_preserve_other_scopes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tabs.json");
        let first = PersistedTabs {
            order: vec![session("one"), session("two")],
            titles: vec![(session("two"), "Second".to_owned())],
        };
        UiPreferences::persist_session_tabs(&path, "/work/a", &first).unwrap();
        let second = PersistedTabs {
            order: vec![session("three")],
            titles: Vec::new(),
        };
        UiPreferences::persist_session_tabs(&path, "/work/b", &second).unwrap();
        assert_eq!(UiPreferences::load_session_tabs(&path, "/work/a").unwrap(), first);
        assert_eq!(UiPreferences::load_session_tabs(&path, "/work/b").unwrap(), second);
        assert_eq!(
            UiPreferences::load_session_tabs(&path, "/work/missing").unwrap(),
            PersistedTabs::default()
        );
        // On-disk shape follows upstream `{"cwd": {"<cwd>": {"tabs": [...]}}}`.
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["cwd"]["/work/a"]["tabs"][1]["sessionID"], "two");
        assert_eq!(saved["cwd"]["/work/a"]["tabs"][1]["title"], "Second");
        assert_eq!(saved["cwd"]["/work/b"]["tabs"][0]["sessionID"], "three");
    }

    #[test]
    fn global_scope_is_parsed_and_roundtrips_the_global_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tabs.json");
        let (scope, diagnostics) = UiPreferences::tab_scope(
            None,
            Some(r#"{"tabs":{"scope":"global"}}"#),
            "/work/a",
        );
        assert_eq!(scope, TabPersistenceScope::Global);
        assert!(diagnostics.is_empty());
        let tabs = PersistedTabs {
            order: vec![session("one")],
            titles: Vec::new(),
        };
        UiPreferences::persist_session_tabs(&path, scope, &tabs).unwrap();
        assert_eq!(UiPreferences::load_session_tabs(&path, scope).unwrap(), tabs);
        // `context/session-tabs.tsx:105-113`: global writes the `global` store,
        // not a `cwd` entry.
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["global"]["tabs"][0]["sessionID"], "one");
        assert!(saved.get("cwd").is_none());
        // Default is `cwd` (`config/index.tsx:334`).
        assert_eq!(
            UiPreferences::tab_scope(None, None, "/work/a").0,
            TabPersistenceScope::Cwd("/work/a")
        );
        assert_eq!(
            UiPreferences::tab_scope(None, Some(r#"{"tabs":{"scope":"cwd"}}"#), "/work/a").0,
            TabPersistenceScope::Cwd("/work/a")
        );
    }

    #[test]
    fn malformed_rows_are_skipped_without_failing_restore() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tabs.json");
        fs::write(
            &path,
            r#"{"cwd":{"/work/a":{"tabs":[
                {"sessionID":"keep","title":"ok"},
                {"sessionID":"keep","title":"duplicate"},
                {"title":"no id"},
                {"sessionID":""},
                {"sessionID":42},
                {"sessionID":"ctl\u0001"},
                {"sessionID":"long-title","title":""}
            ]}}}"#,
        )
        .unwrap();
        let loaded = UiPreferences::load_session_tabs(&path, "/work/a").unwrap();
        assert_eq!(loaded.order, vec![session("keep"), session("long-title")]);
        assert_eq!(loaded.titles, vec![(session("keep"), "ok".to_owned())]);
        // An invalid scope is refused before touching the file.
        assert!(UiPreferences::persist_session_tabs(&path, "", &loaded).is_err());
        assert!(UiPreferences::persist_session_tabs(&path, "bad\u{0}", &loaded).is_err());
    }

    #[test]
    fn missing_or_invalid_file_loads_default_layout() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            UiPreferences::load_session_tabs(&dir.path().join("missing.json"), "/work").unwrap(),
            PersistedTabs::default()
        );
        let path = dir.path().join("tabs.json");
        fs::write(&path, "not-json").unwrap();
        assert!(UiPreferences::load_session_tabs(&path, "/work").is_err());
        fs::write(&path, r#"{"cwd":{"/work":{"tabs":"nope"}}}"#).unwrap();
        assert_eq!(
            UiPreferences::load_session_tabs(&path, "/work").unwrap(),
            PersistedTabs::default()
        );
    }

    #[test]
    fn scope_count_is_bounded_and_new_scope_wins() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tabs.json");
        for index in 0..=MAX_TAB_SCOPES {
            let scope = format!("/work/{index}");
            UiPreferences::persist_session_tabs(
                &path,
                scope.as_str(),
                &PersistedTabs { order: vec![session("s")], titles: Vec::new() },
            )
            .unwrap();
        }
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["cwd"].as_object().unwrap().len(), MAX_TAB_SCOPES);
        assert!(saved["cwd"][format!("/work/{MAX_TAB_SCOPES}")].is_object());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_jsonc_values_and_nested_tui_shape() {
        let text = strip_jsonc(
            r#"{ // comment
          "tui": { "prompt": { "max_width": "auto", }, "theme": "dark" },
          "url": "https://example.test/*",
        }"#,
        )
        .unwrap();
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed["tui"]["prompt"]["max_width"], "auto");
        assert_eq!(parsed["url"], "https://example.test/*");
        let joined = strip_jsonc("1/**/2").unwrap();
        assert!(serde_json::from_str::<Value>(&joined).is_err());
    }

    #[test]
    fn invalid_later_config_keeps_last_good_preferences() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "opencode-ui-config-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let global = dir.join("global.json");
        let project = dir.join("project.json");
        fs::write(&global, r#"{"prompt":{"max_width":88},"theme":"dark"}"#).unwrap();
        fs::write(&project, r#"{"prompt":{"max_width":0},"theme":7}"#).unwrap();

        let prefs = UiPreferences::load(&[global, project], &dir.join("missing-kv.json")).unwrap();
        assert_eq!(prefs.prompt_width, Some(PromptWidth::Fixed(88)));
        assert_eq!(prefs.theme.as_deref(), Some("dark"));
        assert_eq!(prefs.diagnostics.len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    /// TAB-24: `tui.animations` is surfaced as the resolved reduced-motion
    /// flag source; the later config file wins and absent stays `None`
    /// (consumed as `?? true`).
    #[test]
    fn animations_flag_is_surfaced_from_the_last_config_file() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "opencode-ui-anim-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let global = dir.join("global.json");
        let project = dir.join("project.json");
        fs::write(&global, r#"{"animations":true}"#).unwrap();
        fs::write(&project, r#"{"animations":false}"#).unwrap();
        let prefs = UiPreferences::load(&[global, project], &dir.join("missing-kv.json")).unwrap();
        assert_eq!(prefs.animations, Some(false), "later config wins");
        let absent = UiPreferences::load(&[], &dir.join("missing-kv.json")).unwrap();
        assert_eq!(absent.animations, None, "absent => caller resolves `?? true`");
        fs::remove_dir_all(dir).unwrap();
    }

    /// THEME-14: `tui.cursor` is surfaced raw for the theme runtime to parse;
    /// the later config file wins, and an absent value stays `None`.
    #[test]
    fn cursor_object_is_surfaced_from_the_last_config_file() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "opencode-ui-cursor-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let global = dir.join("global.json");
        let project = dir.join("project.json");
        fs::write(&global, r#"{"cursor":{"style":"block","blinking":true}}"#).unwrap();
        fs::write(&project, r#"{"cursor":{"style":"underline","blinking":false}}"#).unwrap();
        let prefs = UiPreferences::load(&[global, project], &dir.join("missing-kv.json")).unwrap();
        assert_eq!(
            prefs.cursor,
            Some(serde_json::json!({"style":"underline","blinking":false}))
        );
        let empty = UiPreferences::load(&[], &dir.join("missing-kv.json")).unwrap();
        assert_eq!(empty.cursor, None);
        fs::remove_dir_all(dir).unwrap();
    }

    /// THEME-16: `terminal.copy` is surfaced raw from the last config file and
    /// resolves to select/manual with a win32-manual default; absent or unknown
    /// values fall back to that platform default.
    #[test]
    fn terminal_copy_is_surfaced_and_resolves_the_copy_policy() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "opencode-ui-termcopy-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let global = dir.join("global.json");
        let project = dir.join("project.json");
        fs::write(&global, r#"{"terminal":{"copy":"select"}}"#).unwrap();
        fs::write(&project, r#"{"terminal":{"copy":"manual"}}"#).unwrap();
        let prefs = UiPreferences::load(&[global, project], &dir.join("missing-kv.json")).unwrap();
        assert_eq!(prefs.terminal_copy.as_deref(), Some("manual"), "later config wins");
        assert_eq!(
            TerminalCopy::from_config(prefs.terminal_copy.as_deref(), false),
            TerminalCopy::Manual
        );
        assert!(TerminalCopy::from_config(prefs.terminal_copy.as_deref(), false)
            .copy_on_select_disabled());

        let empty = UiPreferences::load(&[], &dir.join("missing-kv.json")).unwrap();
        assert_eq!(empty.terminal_copy, None);
        assert_eq!(TerminalCopy::from_config(None, false), TerminalCopy::Select);
        assert_eq!(TerminalCopy::from_config(None, true), TerminalCopy::Manual, "win32 default manual");
        assert_eq!(TerminalCopy::from_config(Some("bogus"), false), TerminalCopy::Select, "unknown falls back");
        assert_eq!(TerminalCopy::from_config(Some("select"), true), TerminalCopy::Select);
        assert_eq!(TerminalCopy::from_config(Some("manual"), false), TerminalCopy::Manual);
        assert!(!TerminalCopy::from_config(Some("select"), false).copy_on_select_disabled());
        fs::remove_dir_all(dir).unwrap();
    }

    /// THEME-16: the resolved `terminal.copy` policy composes with the legacy
    /// `OPENCODE_EXPERIMENTAL_DISABLE_COPY_ON_SELECT` flag exactly as both live
    /// selection-copy sites do. An explicit truthy flag forces manual mode even
    /// when config says `select`; an explicit falsy flag forces copy-on-select
    /// even when config says `manual`; an absent flag defers to the config /
    /// platform default.
    #[test]
    fn terminal_copy_selection_policy_composes_with_the_env_override() {
        let resolve = |raw: Option<&str>, env: Option<&str>, windows: bool| {
            crate::native_text_selection::copy_on_select_disabled(
                env,
                TerminalCopy::from_config(raw, windows).copy_on_select_disabled(),
            )
        };
        // No override: the config / platform default drives both sites.
        assert!(!resolve(Some("select"), None, false));
        assert!(resolve(Some("manual"), None, false));
        assert!(resolve(None, None, true), "win32 default is manual");
        assert!(!resolve(None, None, false), "select elsewhere");
        // The env flag overrides in both directions, at both sites.
        assert!(resolve(Some("select"), Some("true"), false));
        assert!(resolve(Some("select"), Some("1"), false));
        assert!(!resolve(Some("manual"), Some("false"), true));
        assert!(!resolve(Some("manual"), Some("0"), true));
    }

    /// TAB-23: the raw `keybinds` object is surfaced from the last config file
    /// (`config/index.tsx:78` `Schema.optional(TuiKeybind.KeybindOverrides)`),
    /// kept as raw JSON like `cursor`; an absent value stays `None` so the live
    /// resolver falls back to the frozen default keymap.
    #[test]
    fn keybinds_object_is_surfaced_from_the_last_config_file() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "opencode-ui-keybinds-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let global = dir.join("global.json");
        let project = dir.join("project.json");
        fs::write(&global, r#"{"keybinds":{"session_tab_next":"ctrl+n"}}"#).unwrap();
        fs::write(&project, r#"{"keybinds":{"session_tab_close":false}}"#).unwrap();
        let prefs = UiPreferences::load(&[global, project], &dir.join("missing-kv.json")).unwrap();
        assert_eq!(
            prefs.keybinds,
            Some(serde_json::json!({"session_tab_close": false})),
            "later config wins"
        );
        let empty = UiPreferences::load(&[], &dir.join("missing-kv.json")).unwrap();
        assert_eq!(empty.keybinds, None);
        fs::remove_dir_all(dir).unwrap();
    }

    /// CP-36: `prompt.paste` is surfaced for the live fold decision
    /// (`config/index.tsx:144`, `prompt/index.tsx:1463`). Only the two literals
    /// are accepted; anything else is a bounded diagnostic exactly like
    /// `prompt.max_width`, and an absent value stays `None` (treated as fold).
    #[test]
    fn prompt_paste_is_surfaced_and_rejects_non_literal_values() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "opencode-ui-paste-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let global = dir.join("global.json");
        let project = dir.join("project.json");
        fs::write(&global, r#"{"prompt":{"paste":"compact"}}"#).unwrap();
        fs::write(&project, r#"{"prompt":{"paste":"full"}}"#).unwrap();
        let prefs = UiPreferences::load(&[global, project], &dir.join("missing-kv.json")).unwrap();
        assert_eq!(prefs.prompt_paste.as_deref(), Some("full"), "later config wins");
        assert!(prefs.diagnostics.is_empty());

        let invalid = dir.join("invalid.json");
        fs::write(&invalid, r#"{"prompt":{"paste":"yes"}}"#).unwrap();
        let bad = UiPreferences::load(std::slice::from_ref(&invalid), &dir.join("missing-kv.json")).unwrap();
        assert_eq!(bad.prompt_paste, None, "non-literal value is not surfaced");
        assert_eq!(bad.diagnostics.len(), 1, "malformed value is a diagnostic");

        let absent = UiPreferences::load(&[], &dir.join("missing-kv.json")).unwrap();
        assert_eq!(absent.prompt_paste, None, "absent => caller folds");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn preserves_other_kv_and_uses_actual_sidebar_values() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "opencode-ui-prefs-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let path = dir.join("opencode/kv.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"sidebar":"auto","theme":"opencode","keep":7}"#).unwrap();
        UiPreferences::persist_sidebar(&path, true).unwrap();
        let prefs = UiPreferences::load(&[], &path).unwrap();
        assert!(prefs.sidebar_hidden);
        assert_eq!(prefs.theme.as_deref(), Some("opencode"));
        assert_eq!(read_state(&path).unwrap()["keep"], 7);
        fs::remove_dir_all(dir).unwrap();
    }

    /// SIDE-12: the getting-started dismissal round-trips under the exact
    /// upstream key/value shape (`footer.tsx:11-16`) and defaults to `false`
    /// when absent, preserving unrelated KV data.
    #[test]
    fn onboarding_dismissal_round_trips_under_the_getting_started_key() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "opencode-ui-onboarding-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let path = dir.join("opencode/kv.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"sidebar":"auto","keep":7}"#).unwrap();
        // Absent key: upstream `initial: { dismissed: false }`.
        assert!(!UiPreferences::load(&[], &path).unwrap().onboarding_dismissed);
        UiPreferences::dismiss_onboarding(&path, true).unwrap();
        assert!(UiPreferences::load(&[], &path).unwrap().onboarding_dismissed);
        let saved = read_state(&path).unwrap();
        assert_eq!(saved["getting-started"]["dismissed"], true);
        assert_eq!(saved["keep"], 7);
        assert_eq!(saved["sidebar"], "auto");
        fs::remove_dir_all(dir).unwrap();
    }

    /// DIALOG-13: the session picker's scope round-trips under the exact
    /// upstream storage namespace/value shape
    /// (`dialog-session-list.tsx:42-46,224-230`): `"session-list":
    /// {"allProjects": bool}`. A missing key stays `None` so the caller keeps
    /// the config-derived `tabs.scope !== "cwd"` default, and the write never
    /// clobbers unrelated KV entries.
    #[test]
    fn session_scope_round_trips_under_the_session_list_namespace() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "opencode-ui-session-scope-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let path = dir.join("opencode/kv.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"sidebar":"auto","keep":7,"theme":"opencode"}"#).unwrap();
        assert_eq!(
            UiPreferences::load(&[], &path).unwrap().session_all_projects,
            None,
            "never stored => caller falls back to config.tabs.scope"
        );
        UiPreferences::persist_session_scope(&path, true).unwrap();
        assert_eq!(
            UiPreferences::load(&[], &path).unwrap().session_all_projects,
            Some(true)
        );
        let saved = read_state(&path).unwrap();
        assert_eq!(saved["session-list"]["allProjects"], true);
        assert_eq!(saved["keep"], 7);
        assert_eq!(saved["sidebar"], "auto");
        assert_eq!(saved["theme"], "opencode");
        UiPreferences::persist_session_scope(&path, false).unwrap();
        assert_eq!(
            UiPreferences::load(&[], &path).unwrap().session_all_projects,
            Some(false),
            "the explicit cwd scope persists too, not as an absent key"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    /// SIDE-09: the MCP disclosure round-trips under the exact upstream
    /// plugin-namespaced key (`plugin/api.tsx:201` + `sidebar/mcp.tsx:6,96`) and
    /// `{open: bool}` shape, defaults to `None` when absent, and never clobbers
    /// the unrelated bare `"view"` key that `todo.tsx:7` stores on its own
    /// namespace.
    #[test]
    fn mcp_sidebar_open_round_trips_under_the_plugin_namespaced_key() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "opencode-ui-mcp-open-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let path = dir.join("opencode/kv.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // A bare `view` key from todo.tsx's namespace must survive untouched.
        fs::write(&path, br#"{"sidebar":"auto","keep":7,"view":{"open":false}}"#).unwrap();
        // Absent key: `None`, so the view keeps the upstream `open: true` default.
        assert_eq!(UiPreferences::load(&[], &path).unwrap().mcp_sidebar_open, None);
        UiPreferences::persist_mcp_sidebar_open(&path, false).unwrap();
        assert_eq!(
            UiPreferences::load(&[], &path).unwrap().mcp_sidebar_open,
            Some(false)
        );
        let saved = read_state(&path).unwrap();
        assert_eq!(saved["plugin.opencode.sidebar.mcp.view"]["open"], false);
        // The unrelated bare `view` key and other entries are preserved.
        assert_eq!(saved["view"]["open"], false);
        assert_eq!(saved["keep"], 7);
        assert_eq!(saved["sidebar"], "auto");
        // Round-trip back to expanded.
        UiPreferences::persist_mcp_sidebar_open(&path, true).unwrap();
        assert_eq!(
            UiPreferences::load(&[], &path).unwrap().mcp_sidebar_open,
            Some(true)
        );
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod settings_persistence_tests {
    use super::*;
    use crate::native_navigation::TabOrientation;
    use std::fs;

    #[test]
    fn cli_jsonc_layout_write_preserves_unrelated_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, "{ // keep comment\n \"keep\":7, \"tabs\": { \"mode\": \"auto\", },\n}").unwrap();
        UiPreferences::persist_tab_orientation(&path, TabOrientation::Vertical).unwrap();
        let value = parse_jsonc_value(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["keep"], 7);
        assert_eq!(value["tabs"]["mode"], "auto");
        assert_eq!(value["tabs"]["layout"], "vertical");
    }

    #[test]
    fn invalid_tabs_refuses_write_and_keeps_original_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        let original = r#"{"keep":7,"tabs":"invalid"}"#;
        fs::write(&path, original).unwrap();
        assert!(UiPreferences::persist_tab_orientation(&path, TabOrientation::Vertical).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }
}

#[cfg(test)]
mod markdown_mode_tests {
    use super::*;

    #[test]
    fn disk_source_is_selected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"session":{"markdown":"source"}}"#).unwrap();
        assert_eq!(UiPreferences::markdown_mode(Some(&path), None).0.as_deref(), Some("source"));
    }

    #[test]
    fn inline_rendered_overrides_disk_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"session":{"markdown":"source"}}"#).unwrap();
        assert_eq!(UiPreferences::markdown_mode(Some(&path), Some(r#"{"session":{"markdown":"rendered"}}"#)).0.as_deref(), Some("rendered"));
    }

    #[test]
    fn absent_markdown_returns_none_for_rendered_upstream_default() {
        assert_eq!(UiPreferences::markdown_mode(None, None), (None, Vec::<String>::new()));
        assert_eq!(UiPreferences::markdown_mode(None, Some(r#"{"session":{}}"#)), (None, Vec::<String>::new()));
    }

    #[test]
    fn invalid_value_is_generic_diagnostic_without_content() {
        let secret = "SECRET_MARKDOWN_VALUE";
        let (_, diagnostics) = UiPreferences::markdown_mode(None, Some(&format!(r#"{{"session":{{"markdown":"{secret}"}}}}"#)));
        assert_eq!(diagnostics, vec!["invalid session.markdown value"]);
        assert!(diagnostics.iter().all(|line| !line.contains(secret)));
    }

    #[test]
    fn inline_exact_max_bytes_valid_json_is_accepted() {
        let base = r#"{"session":{"markdown":"source"}}"#;
        let inline = format!("{}{}", base, " ".repeat(MAX_CONFIG_BYTES - base.len()));
        assert_eq!(inline.len(), MAX_CONFIG_BYTES);
        assert_eq!(UiPreferences::markdown_mode(None, Some(&inline)).0.as_deref(), Some("source"));
        assert!(UiPreferences::markdown_mode(None, Some(&inline)).1.is_empty());
    }

    #[test]
    fn oversized_inline_and_disk_reject_without_overriding_valid_prior() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, "x".repeat(MAX_CONFIG_BYTES + 1)).unwrap();
        let oversized_inline = "y".repeat(MAX_CONFIG_BYTES + 1);
        let (selected, diagnostics) = UiPreferences::markdown_mode(Some(&path), Some(&oversized_inline));
        assert_eq!(selected, None);
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics, vec!["unable to read bounded global CLI configuration", "inline CLI configuration exceeds size limit"]);

        fs::write(&path, r#"{"session":{"markdown":"source"}}"#).unwrap();
        let (selected, diagnostics) = UiPreferences::markdown_mode(Some(&path), Some(&oversized_inline));
        assert_eq!(selected.as_deref(), Some("source"));
        assert_eq!(diagnostics, vec!["inline CLI configuration exceeds size limit"]);
    }

    #[test]
    fn malformed_jsonc_reports_generic_diagnostic_without_secret() {
        let secret = "SECRET_MALFORMED_MARKDOWN";
        let malformed = format!(r#"{{"session":{{"markdown":"source",}},"secret":"{secret}""#);
        let (selected, diagnostics) = UiPreferences::markdown_mode(None, Some(&malformed));
        assert_eq!(selected, None);
        assert_eq!(diagnostics, vec!["invalid inline CLI configuration"]);
        assert!(diagnostics.iter().all(|line| !line.contains(secret)));
    }
}

#[cfg(test)]
mod session_scrollbar_tests {
    use super::*;

    #[test]
    fn absent_scrollbar_keeps_the_upstream_off_default() {
        assert_eq!(UiPreferences::session_scrollbar(None, None), (false, Vec::<String>::new()));
        assert_eq!(UiPreferences::session_scrollbar(None, Some(r#"{"session":{}}"#)), (false, Vec::<String>::new()));
    }

    #[test]
    fn inline_true_overrides_disk_false() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"session":{"scrollbar":false}}"#).unwrap();
        assert_eq!(UiPreferences::session_scrollbar(Some(&path), None), (false, Vec::<String>::new()));
        assert_eq!(
            UiPreferences::session_scrollbar(Some(&path), Some(r#"{"session":{"scrollbar":true}}"#)),
            (true, Vec::<String>::new())
        );
    }

    #[test]
    fn non_boolean_is_a_generic_diagnostic_without_content() {
        let secret = "SECRET_SCROLLBAR_VALUE";
        let (selected, diagnostics) =
            UiPreferences::session_scrollbar(None, Some(&format!(r#"{{"session":{{"scrollbar":"{secret}"}}}}"#)));
        assert!(!selected);
        assert_eq!(diagnostics, vec!["invalid session.scrollbar value"]);
        assert!(diagnostics.iter().all(|line| !line.contains(secret)));
    }
}

mod session_tps_tests {
    use super::*;

    #[test]
    fn absent_tps_keeps_the_upstream_on_default() {
        // `config/index.tsx:328`: `input.session?.tps ?? true`.
        assert_eq!(UiPreferences::session_tps(None, None), (true, Vec::<String>::new()));
        assert_eq!(UiPreferences::session_tps(None, Some(r#"{"session":{}}"#)), (true, Vec::<String>::new()));
    }

    #[test]
    fn inline_false_overrides_disk_true() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"session":{"tps":true}}"#).unwrap();
        assert_eq!(UiPreferences::session_tps(Some(&path), None), (true, Vec::<String>::new()));
        assert_eq!(
            UiPreferences::session_tps(Some(&path), Some(r#"{"session":{"tps":false}}"#)),
            (false, Vec::<String>::new())
        );
    }

    #[test]
    fn non_boolean_is_a_generic_diagnostic_without_content() {
        let secret = "SECRET_TPS_VALUE";
        let (selected, diagnostics) =
            UiPreferences::session_tps(None, Some(&format!(r#"{{"session":{{"tps":"{secret}"}}}}"#)));
        assert!(selected, "invalid value keeps the upstream default");
        assert_eq!(diagnostics, vec!["invalid session.tps value"]);
        assert!(diagnostics.iter().all(|line| !line.contains(secret)));
    }
}

#[cfg(test)]
mod prompt_image_preview_tests {
    use super::*;

    #[test]
    fn cp38_absent_image_preview_keeps_the_upstream_on_default() {
        // `config/index.tsx:147` + `component/prompt/index.tsx:1699`.
        assert_eq!(
            UiPreferences::prompt_image_preview(None, None),
            (true, Vec::<String>::new())
        );
        assert_eq!(
            UiPreferences::prompt_image_preview(None, Some(r#"{"prompt":{}}"#)),
            (true, Vec::<String>::new())
        );
    }

    #[test]
    fn cp38_inline_false_overrides_disk_true() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"prompt":{"image_preview":true}}"#).unwrap();
        assert_eq!(
            UiPreferences::prompt_image_preview(Some(&path), None),
            (true, Vec::<String>::new())
        );
        assert_eq!(
            UiPreferences::prompt_image_preview(
                Some(&path),
                Some(r#"{"prompt":{"image_preview":false}}"#)
            ),
            (false, Vec::<String>::new())
        );
    }

    #[test]
    fn cp38_non_boolean_is_a_generic_diagnostic_without_content() {
        let secret = "SECRET_PREVIEW_VALUE";
        let (selected, diagnostics) = UiPreferences::prompt_image_preview(
            None,
            Some(&format!(r#"{{"prompt":{{"image_preview":"{secret}"}}}}"#)),
        );
        assert!(selected, "invalid value keeps the upstream default");
        assert_eq!(diagnostics, vec!["invalid prompt.image_preview value"]);
        assert!(diagnostics.iter().all(|line| !line.contains(secret)));
    }
}

#[cfg(test)]
mod diff001_preferences_tests {
    use super::*;

    #[test]
    fn diff001_config_parse_absent_auto_split_unified() {
        assert_eq!(UiPreferences::diffs_view(None, None).0, crate::native_diff_view::DiffViewPreference::Auto);
        for (value, expected) in [
            ("auto", crate::native_diff_view::DiffViewPreference::Auto),
            ("split", crate::native_diff_view::DiffViewPreference::Split),
            ("unified", crate::native_diff_view::DiffViewPreference::Unified),
        ] {
            assert_eq!(UiPreferences::diffs_view(None, Some(&format!(r#"{{"diffs":{{"view":"{value}"}}}}"#))).0, expected);
        }
    }

    #[test]
    fn diff001_unknown_and_case_mismatch_are_invalid() {
        for value in ["unknown", "AUTO", "Split", "UNIFIED"] {
            let (selected, diagnostics) = UiPreferences::diffs_view(
                None,
                Some(&format!(r#"{{"diffs":{{"view":"{value}"}}}}"#)),
            );
            assert_eq!(selected, crate::native_diff_view::DiffViewPreference::Auto);
            assert_eq!(diagnostics, vec!["invalid diffs.view value"]);
        }
    }

    #[test]
    fn diff001_inline_overrides_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(&path, r#"{"diffs":{"view":"split"}}"#).unwrap();
        assert_eq!(UiPreferences::diffs_view(Some(&path), None).0, crate::native_diff_view::DiffViewPreference::Split);
        assert_eq!(UiPreferences::diffs_view(Some(&path), Some(r#"{"diffs":{"view":"unified"}}"#)).0, crate::native_diff_view::DiffViewPreference::Unified);
    }
}

// ---------------------------------------------------------------------------
// macOS platform path-alias coverage.
//
// macOS resolves `/var` to `/private/var`, so the owned state store is reachable
// through the platform `$TMPDIR` alias. These tests pin that an aliased
// destination is still recognised as the same owned state file, that unrelated
// keys survive a write, and that symlink/hardlink destinations are refused.
//
// They live here rather than in a `tests/` target because `UiPreferences`
// resolves against the real crate modules (`native_diff_view`, `native_tabs`,
// `native_theme_runtime`); a standalone `#[path]` target cannot carry that
// closure without dragging in the whole view layer.
// ---------------------------------------------------------------------------
#[cfg(all(test, target_os = "macos"))]
mod platform_alias_tests {
    use super::UiPreferences;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        path::PathBuf,
    };

    struct Fixture {
        root: PathBuf,
        alias: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let canonical = std::env::temp_dir().canonicalize().unwrap();
            assert!(
                canonical.starts_with("/private/var"),
                "macOS test temp directory must use the platform var alias"
            );
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let root = canonical.join(format!(
                "state-alias-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
            let alias = PathBuf::from("/").join(root.strip_prefix("/private").unwrap());
            Self { root, alias }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn platform_var_alias_loads_existing_preferences_without_diagnostic() {
        let fixture = Fixture::new();
        fs::write(
            fixture.root.join("kv.json"),
            br#"{"theme":"nord","sidebar":"hide","unrelated":7}"#,
        )
        .unwrap();
        let preferences = UiPreferences::load(&[], &fixture.alias.join("kv.json")).unwrap();
        assert!(
            preferences.diagnostics.is_empty(),
            "{:?}",
            preferences.diagnostics
        );
        assert_eq!(preferences.theme.as_deref(), Some("nord"));
        assert!(preferences.sidebar_hidden);
    }

    #[test]
    fn platform_var_alias_persists_without_replacing_unrelated_preferences() {
        let fixture = Fixture::new();
        fs::write(fixture.root.join("kv.json"), br#"{"unrelated":7}"#).unwrap();
        UiPreferences::persist_sidebar(&fixture.alias.join("kv.json"), true).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.root.join("kv.json")).unwrap()).unwrap();
        assert_eq!(value["unrelated"], 7);
        assert_eq!(value["sidebar"], "hide");
    }

    #[test]
    fn platform_var_alias_creates_missing_owned_state_parent() {
        let fixture = Fixture::new();
        UiPreferences::persist_theme(&fixture.alias.join("state/kv.json"), Some("nord")).unwrap();
        assert_eq!(
            fs::metadata(fixture.root.join("state"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            UiPreferences::load(&[], &fixture.alias.join("state/kv.json"))
                .unwrap()
                .theme
                .as_deref(),
            Some("nord")
        );
    }

    #[test]
    fn platform_alias_does_not_allow_nested_symlink_redirection() {
        let fixture = Fixture::new();
        let outside = fixture.root.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("sentinel"), b"unchanged").unwrap();
        symlink(&outside, fixture.root.join("state")).unwrap();
        assert!(UiPreferences::persist_sidebar(&fixture.alias.join("state/kv.json"), true).is_err());
        assert!(!outside.join("kv.json").exists());
        assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"unchanged");
    }

    #[test]
    fn platform_alias_does_not_allow_hardlinked_state_destination() {
        let fixture = Fixture::new();
        let target = fixture.root.join("target.json");
        let bytes = br#"{"unrelated":7}"#;
        fs::write(&target, bytes).unwrap();
        fs::hard_link(&target, fixture.root.join("kv.json")).unwrap();
        assert!(UiPreferences::persist_sidebar(&fixture.alias.join("kv.json"), true).is_err());
        assert_eq!(fs::read(target).unwrap(), bytes);
    }
}

// ── THEME-13: last usable palette persisted beside theme_mode ──────────
#[cfg(test)]
mod theme13_palette_cache_tests {
    use super::*;
    use crate::native_theme_runtime::{
        ProbeOutcome, Slot, SystemThemeState, TerminalPalette, ThemeMode,
    };

    fn cached_palette() -> TerminalPalette {
        TerminalPalette::new(
            Some([0xff, 0xff, 0xff, 0xff]),
            Some([0x1a, 0x1a, 0x1a, 0x00]),
            (0..16)
                .map(|slot| [slot as u8, slot as u8, slot as u8, 0x80])
                .collect(),
        )
    }

    /// Persisting the cache overwrites only its key: `theme`/`theme_mode` beside
    /// it survive, and the value always carries the full 16-slot shape.
    #[test]
    fn theme13_persist_round_trip_preserves_theme_mode() {
        clear_active_state_path();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/kv.json");
        UiPreferences::persist_theme_selection(&path, "system", "light").unwrap();
        let palette = cached_palette();
        UiPreferences::persist_terminal_palette(&path, &palette).unwrap();

        let state = read_state(&path).unwrap();
        assert_eq!(state.get("theme").and_then(Value::as_str), Some("system"));
        assert_eq!(state.get("theme_mode").and_then(Value::as_str), Some("light"));
        assert!(state.get(SYSTEM_TERMINAL_PALETTE_KEY).is_some());
        assert_eq!(state.len(), 3);
        assert_eq!(UiPreferences::cached_terminal_palette(&path).unwrap(), palette);
        clear_active_state_path();
    }

    /// A usable cache paints a `system` theme on the first frame with no reply.
    #[test]
    fn theme13_cold_start_system_theme_paints_from_cache() {
        clear_active_state_path();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/kv.json");
        UiPreferences::persist_terminal_palette(&path, &cached_palette()).unwrap();

        let probe = UiPreferences::cold_start_system_theme(&path, None, ThemeMode::Light);
        assert!(!probe.uses_fallback(), "cached palette paints on first frame");
        assert_eq!(probe.mode(), ThemeMode::Dark, "cached dark bg wins over startup light");
        let painted = probe.system_theme().unwrap();
        // `system_theme()` returns the generated `Palette`; the `system` name
        // lives on `RuntimeTheme`. The generated background is transparent,
        // unlike the built-in palette — the slot assertions below confirm the
        // cached terminal colors reached the first frame.
        assert_eq!(painted.get(Slot::Background)[3], 0);
        assert_eq!(painted.get(Slot::Primary), [6, 6, 6, 0x80]);
        assert_eq!(painted.get(Slot::Error), [1, 1, 1, 0x80]);
        assert_eq!(painted.get(Slot::Warning), [3, 3, 3, 0x80]);
        assert_eq!(painted.get(Slot::Success), [2, 2, 2, 0x80]);
        assert_eq!(painted.get(Slot::Background)[3], 0, "alpha 0 stays 0");
        assert_eq!(probe.cached().unwrap().palette.len(), 16);
        clear_active_state_path();
    }

    /// A `Usable` reply persists the new palette back to the same state file,
    /// keeping real indexed slots even though the shipping reply is partial.
    #[test]
    fn theme13_explicit_cold_start_persists_usable_reply() {
        clear_active_state_path();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/kv.json");
        let first = cached_palette();
        UiPreferences::persist_theme(&path, Some("system")).unwrap();
        UiPreferences::persist_terminal_palette(&path, &first).unwrap();

        let mut probe = UiPreferences::cold_start_system_theme(&path, None, ThemeMode::Light);
        assert!(!probe.uses_fallback());
        assert_eq!(probe.after_paint(), ProbeOutcome::Started);
        let reply = TerminalPalette::new(
            Some([0x77, 0x77, 0x77, 0xff]),
            Some([0x22, 0x22, 0x22, 0xff]),
            Vec::new(),
        );
        assert_eq!(probe.palette_reply(reply.clone()), ProbeOutcome::Usable);
        let persisted = UiPreferences::cached_terminal_palette(&path).unwrap();
        assert_eq!(persisted.default_foreground, reply.default_foreground);
        assert_eq!(persisted.default_background, reply.default_background);
        assert_eq!(persisted.palette.len(), 16, "partial reply keeps richer cached slots");
        assert_eq!(persisted.palette[6], first.palette[6]);
        let state = read_state(&path).unwrap();
        assert_eq!(state.get("theme").and_then(Value::as_str), Some("system"));
        clear_active_state_path();
    }

    /// Missing or unusable caches fail closed to the built-in fallback.
    #[test]
    fn theme13_missing_or_unusable_cache_fails_closed() {
        clear_active_state_path();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/kv.json");
        assert_eq!(UiPreferences::cached_terminal_palette(&path), None);
        assert!(UiPreferences::boot_system_theme(&path, ThemeMode::Dark).is_none());
        let probe = UiPreferences::cold_start_system_theme(&path, None, ThemeMode::Dark);
        assert!(probe.uses_fallback());
        let unusable = TerminalPalette::new(None, None, vec![[0, 0, 0, 0xff]]);
        assert!(UiPreferences::persist_terminal_palette(&path, &unusable).is_err());
        clear_active_state_path();
    }

    /// The shipped `cold_start(None, ..)` seam resolves the cache and its
    /// write-back path from the client state file registered by `load`.
    #[test]
    fn theme13_shipped_none_cold_start_uses_registered_path() {
        clear_active_state_path();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/kv.json");
        let first = cached_palette();
        UiPreferences::persist_theme(&path, Some("system")).unwrap();
        UiPreferences::persist_terminal_palette(&path, &first).unwrap();

        // Stand-in for `load`'s production-only registration.
        set_active_state_path(&path);
        assert_eq!(active_state_path(), Some(path.clone()));
        let mut probe = SystemThemeState::cold_start(None, None, ThemeMode::Light);
        assert!(!probe.uses_fallback(), "cached palette paints on first frame");
        assert_eq!(probe.mode(), ThemeMode::Dark);
        assert_eq!(probe.request_probe(), ProbeOutcome::Idle, "no query before paint");
        assert_eq!(probe.after_paint(), ProbeOutcome::Started);
        let reply = TerminalPalette::new(
            Some([0x0f, 0x0f, 0x0f, 0xff]),
            Some([0xf0, 0xf0, 0xf0, 0xff]),
            Vec::new(),
        );
        assert_eq!(probe.palette_reply(reply.clone()), ProbeOutcome::Usable);
        let persisted = UiPreferences::cached_terminal_palette(&path).unwrap();
        assert_eq!(persisted.default_background, reply.default_background);
        assert_eq!(persisted.palette, first.palette, "partial reply keeps 16 real slots");
        clear_active_state_path();
    }

    /// The real production boot sequence, exercised through the always-compiled
    /// staging helper that `load` calls: a fresh boot registers the state path,
    /// last usable palette and system selection; `builtin_default` paints the
    /// cached `system` theme on the very first frame; the shipped
    /// `cold_start(None, ..)` seam paints the same palette with no OSC query
    /// before paint; a `Usable` reply persists the next cache beside
    /// `theme_mode`; a second `system` boot paints from it. This also covers
    /// the sticky-flag regression: a non-system boot on the same thread never
    /// consumes a stale system selection.
    #[test]
    fn theme13_full_boot_load_builtin_default_cold_start_sequence() {
        use crate::native_theme_runtime::RuntimeTheme;
        clear_active_state_path();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/kv.json");
        let first = cached_palette();
        UiPreferences::persist_theme_selection(&path, "system", "dark").unwrap();
        UiPreferences::persist_terminal_palette(&path, &first).unwrap();

        // Stand-in for `load` (production): reset, then stage from the state
        // object it read. The helper is the exact code `load` calls.
        reset_boot_theme_state();
        UiPreferences::stage_boot_system_theme(&path, Some("system"));
        assert_eq!(active_state_path(), Some(path.clone()));

        // `load_native_theme("system", ..)` -> `builtin_default` consumes the
        // staged cache once and paints `system` on the very first frame.
        let painted = RuntimeTheme::builtin_default(ThemeMode::Light);
        assert_eq!(painted.name, "system");
        assert_eq!(painted.mode, ThemeMode::Dark, "cached dark bg wins over startup light");
        assert_eq!(painted.palette.get(Slot::Primary), [6, 6, 6, 0x80]);
        assert_eq!(painted.palette.get(Slot::Background)[3], 0, "alpha 0 stays 0");

        // Consumed once: later built-in resolutions stay the shipped default.
        assert_eq!(RuntimeTheme::builtin_default(ThemeMode::Dark).name, "opencode");

        // The shipped loop's cold_start(None, ..) seam resolves the same cache
        // from the state path staged above, with no query before first paint.
        let mut probe = SystemThemeState::cold_start(None, None, ThemeMode::Light);
        assert!(!probe.uses_fallback());
        assert_eq!(probe.mode(), ThemeMode::Dark);
        assert_eq!(probe.request_probe(), ProbeOutcome::Idle, "no query before paint");
        assert_eq!(probe.after_paint(), ProbeOutcome::Started);

        // Usable reply persists the next cache beside theme_mode, keeping the
        // real indexed slots even though the shipping reply is OSC 10/11-only.
        let reply = TerminalPalette::new(
            Some([0x10, 0x10, 0x10, 0xff]),
            Some([0xe0, 0xe0, 0xe0, 0xff]),
            Vec::new(),
        );
        assert_eq!(probe.palette_reply(reply.clone()), ProbeOutcome::Usable);
        let persisted = UiPreferences::cached_terminal_palette(&path).unwrap();
        assert_eq!(persisted.default_background, reply.default_background);
        assert_eq!(persisted.palette, first.palette, "real slots survive partial reply");

        // Regression: a non-system boot on the same thread must not inherit a
        // stale system flag and consume the cached palette.
        reset_boot_theme_state();
        UiPreferences::stage_boot_system_theme(&path, Some("light"));
        assert_eq!(
            RuntimeTheme::builtin_default(ThemeMode::Dark).name,
            "opencode",
            "non-system boot never paints a stale system palette",
        );

        // A second system boot paints immediately from the persisted palette,
        // whose background is now the light color reported by the reply.
        reset_boot_theme_state();
        UiPreferences::stage_boot_system_theme(&path, Some("system"));
        let second = RuntimeTheme::builtin_default(ThemeMode::Light);
        assert_eq!(second.name, "system");
        assert_eq!(second.mode, ThemeMode::Light);
        assert_eq!(second.palette.get(Slot::Primary), [6, 6, 6, 0x80]);
        clear_active_state_path();
    }
}

#[cfg(test)]
mod cp26_cp27_v4_preference_tests {
    use super::*;

    #[test]
    fn cp27_v4_terminal_kj_and_config_merge() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.json");
        fs::write(
            &path,
            r#"{"keybinds":{"composer.terminal.up":"x","composer.terminal.down":"down","composer.shell.kill":"ctrl+x"},"theme":{"name":"disk","mode":"dark"}}"#,
        )
        .unwrap();
        let inline = r#"{"keybinds":{"composer.terminal.down":{"key":"j","ctrl":true}},"theme":{"mode":"light"}}"#;
        let merged = UiPreferences::keybinds(Some(&path), Some(inline)).unwrap();
        let terminal = UiPreferences::terminal_shortcuts(Some(&merged));
        assert_eq!(terminal.up, vec!["x"]);
        assert_eq!(terminal.down, vec!["ctrl+j"]);
        assert_eq!(terminal.select, vec!["return"]);
        let shell = UiPreferences::shell_shortcuts(Some(&merged));
        assert_eq!(shell.kill.as_deref(), Some("ctrl+x"));
        let document = merged_cli_document(Some(&path), Some(inline)).unwrap();
        assert_eq!(document["theme"]["name"], "disk");
        assert_eq!(document["theme"]["mode"], "light");
        assert_eq!(document["keybinds"]["composer.terminal.up"], "x");
        let disabled = UiPreferences::terminal_shortcuts(Some(&serde_json::json!({
            "composer.terminal.up": false,
            "composer.terminal.down": "none"
        })));
        assert!(disabled.up.is_empty() && disabled.down.is_empty());
    }

    #[test]
    fn cp26_v4_selection_namespace_migration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kv.json");
        fs::write(
            &path,
            br#"{"terminal-selection":{"session-a":"pty_persistent_7"},"theme":"keep"}"#,
        )
        .unwrap();
        assert_eq!(
            UiPreferences::load_terminal_selection(&path, "session-a").unwrap().as_deref(),
            Some("pty_persistent_7")
        );
        UiPreferences::persist_terminal_selection(&path, "session-b", Some("pty_persistent_8")).unwrap();
        let state: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(state["theme"], "keep");
        assert!(state.get("terminal-selection").is_none());
        assert_eq!(state[TERMINAL_SELECTION_KEY]["sessions"]["session-a"], "pty_persistent_7");
        assert_eq!(state[TERMINAL_SELECTION_KEY]["sessions"]["session-b"], "pty_persistent_8");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn cp26_v4_selection_stale_temp_and_write_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kv.json");
        let stale = dir.path().join(format!(".kv.json.{}.0.tmp", std::process::id()));
        fs::write(&stale, b"stale").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&stale, fs::Permissions::from_mode(0o600)).unwrap();
            NEXT_TEMP.store(0, Ordering::Relaxed);
        }
        UiPreferences::persist_terminal_selection(&path, "session-a", Some("pty_persistent_1")).unwrap();
        assert!(!stale.exists(), "safe stale temp collision must be reclaimed");
        let before = fs::read(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
        }
        let failed = UiPreferences::persist_terminal_selection(&path, "session-a", Some("pty_persistent_2"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        }
        assert!(failed.is_err(), "write refusal must be reported, not silently accepted");
        assert_eq!(fs::read(&path).unwrap(), before, "failed write preserves last good selection");
    }

    #[test]
    fn cp26_v4_selection_two_process_merge() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kv.json");
        let mut children = Vec::new();
        for (session, terminal) in [("session-a", "pty_persistent_11"), ("session-b", "pty_persistent_12")] {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "cp26_cp27_v4_preference_tests::cp26_v4_selection_merge_worker",
                    "--nocapture",
                ])
                .env("OC2_SELECTION_TEST_PATH", &path)
                .env("OC2_SELECTION_TEST_SESSION", session)
                .env("OC2_SELECTION_TEST_TERMINAL", terminal)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            children.push(child);
        }
        for mut child in children {
            let status = child.wait().unwrap();
            assert!(status.success(), "selection worker failed: {status:?}");
        }
        assert_eq!(
            UiPreferences::load_terminal_selection(&path, "session-a").unwrap().as_deref(),
            Some("pty_persistent_11")
        );
        assert_eq!(
            UiPreferences::load_terminal_selection(&path, "session-b").unwrap().as_deref(),
            Some("pty_persistent_12")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn cp26_v4_selection_merge_worker() {
        let Some(path) = std::env::var_os("OC2_SELECTION_TEST_PATH") else {
            return;
        };
        UiPreferences::persist_terminal_selection(
            Path::new(&path),
            &std::env::var("OC2_SELECTION_TEST_SESSION").unwrap(),
            Some(&std::env::var("OC2_SELECTION_TEST_TERMINAL").unwrap()),
        )
        .unwrap();
    }
}
