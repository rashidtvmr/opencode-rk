#![forbid(unsafe_code)]
//! Runtime theme engine (new): upstream-parity palette resolution shared with
//! the native painter. Sibling of (not a rewrite of) the frozen legacy
//! `native_theme` module; its contracts remain untouched.
//!
//! Upstream evidence (pinned `sources/upstream.lock.json` pin, read-only
//! checkout at HEAD 95daf90670b7c039c436c85537da5fbfe2205b41):
//!
//! - `packages/tui/src/theme/assets/opencode.json`: `defs` map (darkStep1..
//!   darkStep12, lightStep1..lightStep12, darkSecondary, darkAccent, darkRed,
//!   darkOrange, darkGreen, darkCyan, darkYellow + light* counterparts) and a
//!   50-key `theme` table. The 10 core roles map: background=`darkStep1`/
//!   `lightStep1`, backgroundPanel=Step2, backgroundElement=Step3,
//!   border=Step7, primary=Step9, text=Step12, textMuted=Step11,
//!   error=`darkRed`/`lightRed`, warning=`darkOrange`/`lightOrange`,
//!   success=`darkGreen`/`lightGreen`.
//! - `packages/tui/src/theme/index.ts`: `resolveTheme(theme, mode)` resolves
//!   each `ColorValue` = hex string | reference name | `{dark,light}` variant;
//!   references walk `defs` then `theme.theme` and throw when missing; the
//!   `chain` parameter is the drift guard this module bounds with depth 32 +
//!   visited membership. `terminalMode(colors)` = luminance
//!   `0.299r + 0.587g + 0.114b > 0.5` (unit colors) → light, else dark.
//! - `packages/tui/src/config/index.tsx` line 63: `theme: Schema.optional(
//!   Schema.String)` — configuration persists only the theme NAME. No mode
//!   field exists in the persisted schema, so no mode field is invented here;
//!   mode is runtime (terminal probe / theme.switch_mode action per
//!   `packages/tui/src/config/keybind.ts`).
//!
//! Overlay alphas verified from upstream source by the lane package:
//! `packages/tui/src/ui/dialog.tsx` dims the full viewport with black
//! alpha 150, and the narrow `session/index.tsx` sidebar overlay dims with
//! black alpha 70. Both are exposed here as constants.
//!
//! Guarantees of this module: pure functions allocate only bounded tables;
//! the loader reads ONLY explicitly supplied paths (no env, no user-DB, no
//! secret/log sources) with a 256 KiB per-file cap, strict JSON, and typed
//! failure for every unusable config. Missing config paths are not an error —
//! they resolve to the shipped upstream default theme, honestly named.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

// ── Bounds ────────────────────────────────────────────────────────────

/// Palette slots (upstream core role set).
pub const ROLE_COUNT: usize = 10;
/// Maximum keys accepted in `defs` or `theme` tables.
pub const MAX_MAP_KEYS: usize = 128;
/// Maximum key/alias-name length in bytes.
pub const MAX_KEY_BYTES: usize = 64;
/// Maximum hex token bytes (`#RRGGBBAA` = 9).
pub const MAX_COLOR_TOKEN_BYTES: usize = 9;
/// Alias recursion bound (upstream chain drift guard, bounded for O(1)).
pub const MAX_ALIAS_DEPTH: usize = 32;
/// Per-file cap for runtime config JSON reads.
pub const MAX_CONFIG_JSON_BYTES: usize = 256 * 1024;
/// Full-viewport dialog overlay alpha (`packages/tui/src/ui/dialog.tsx`).
pub const OVERLAY_DIALOG_ALPHA: u8 = 150;
/// Narrow sidebar overlay alpha (`packages/tui/src/session/index.tsx`).
pub const OVERLAY_SIDEBAR_ALPHA: u8 = 70;

// ── Mode ──────────────────────────────────────────────────────────────

/// Theme mode. The persisted upstream schema carries only a theme NAME;
/// the mode is a runtime decision (terminal probe or theme.switch_mode).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    /// Upstream variant key in `{dark, light}` ColorValues.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

impl fmt::Display for ThemeMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

/// Upstream `terminalMode` luminance rule on an RGB terminal probe
/// (colors scaled to 0..255 upstream compares in 0..1; the caller must
/// probe real terminal colors — when none exist upstream resolves no
/// system theme, so without a probe the product default stays Dark).
#[must_use]
pub fn terminal_mode(r: u8, g: u8, b: u8) -> ThemeMode {
    let lum = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
    if lum / 255.0 > 0.5 {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    }
}

// ── Source-over compositing ───────────────────────────────────────────

/// Straight-alpha source-over compositing with round-to-nearest, matching
/// the float expression `(co*ao + cb*ab*(1-ao)) / out_a` rounded by
/// `Math.round` upstream. Fully integer arithmetic (no float rounding
/// drift). Alpha: `ao + ab*(1-ao)`; when the base is opaque the result is
/// always opaque (255), which is the native cell contract.
///
/// Dimming a known region before FFI uses an opaque base plus a black
/// overlay with the region's alpha, so every terminal cell color is a
/// deterministic opaque RGB — measured native RGBA alpha blending is NOT
/// asserted.
#[must_use]
pub fn source_over(base: [u8; 4], overlay: [u8; 4]) -> [u8; 4] {
    let ao = u32::from(overlay[3]);
    let ab = u32::from(base[3]);
    let out_a_num = ao * 255 + ab * (255 - ao);
    if out_a_num == 0 {
        return [0, 0, 0, 0];
    }
    let mut out = [0u8; 4];
    out[3] = ((out_a_num + 127) / 255) as u8;
    for i in 0..3 {
        let num = u32::from(overlay[i]) * ao * 255 + u32::from(base[i]) * ab * (255 - ao);
        // round-to-nearest integer trick: floor((2*num + den) / (2*den));
        // max operand 33_227_775 fits u32 comfortably.
        let den = out_a_num;
        out[i] = ((num * 2 + den) / (2 * den)) as u8;
    }
    out
}

/// Convenience dim: composite `base` under a black overlay (upstream dim
/// overlay is exactly `rgba(0,0,0,alpha)`), producing an opaque result.
#[must_use]
pub fn dim(base: [u8; 4], alpha: u8) -> [u8; 4] {
    source_over(base, [0, 0, 0, alpha])
}

// ── Hex parsing (4 upstream forms) ────────────────────────────────────

/// Hex color parse errors, fail-closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HexError {
    /// No leading `#`.
    MissingHash,
    /// Digit count not in {3, 4, 6, 8}.
    BadLength,
    /// Non-hex byte at position (0-based within the token).
    BadDigit { pos: usize },
}

impl fmt::Display for HexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingHash => write!(f, "hex color must start with '#'"),
            Self::BadLength => write!(f, "hex color must have 3, 4, 6, or 8 digits"),
            Self::BadDigit { pos } => write!(f, "invalid hex digit at position {pos}"),
        }
    }
}

/// Parse `#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA` into `[r,g,b,a]`.
/// Short digits double per CSS semantics (`#abc` = 0xAA,0xBB,0xCC);
/// 3-digit form is opaque.
#[must_use]
pub fn parse_color(token: &str) -> Result<[u8; 4], HexError> {
    let bytes = token.as_bytes();
    if bytes.is_empty() || bytes[0] != b'#' {
        return Err(HexError::MissingHash);
    }
    match bytes.len() - 1 {
        3 | 4 | 6 | 8 => {}
        _ => return Err(HexError::BadLength),
    }
    let digits = bytes.len() - 1;
    let short = digits == 3 || digits == 4;
    let byte_digit = |pos: usize| -> Result<u8, HexError> {
        let at = 1 + pos;
        match bytes.get(at) {
            Some(b'0'..=b'9') => Ok(bytes[at] - b'0'),
            Some(b'a'..=b'f') => Ok(bytes[at] - b'a' + 10),
            Some(b'A'..=b'F') => Ok(bytes[at] - b'A' + 10),
            _ => Err(HexError::BadDigit { pos: at }),
        }
    };
    let mut out = [0u8; 4];
    let mut cursor = 0usize;
    for step in 0..4 {
        if step == 3 && matches!(digits, 3 | 6) {
            out[3] = 0xFF;
            break;
        }
        out[step] = if short {
            let d = byte_digit(cursor)?;
            cursor += 1;
            d * 17
        } else {
            let hi = byte_digit(cursor)?;
            cursor += 1;
            let lo = byte_digit(cursor)?;
            cursor += 1;
            hi * 16 + lo
        };
    }
    Ok(out)
}

// ── Palette slots ─────────────────────────────────────────────────────

/// The 10 core palette slots, keyed by exact upstream role names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Background,
    BackgroundPanel,
    BackgroundElement,
    Text,
    TextMuted,
    Primary,
    Border,
    Error,
    Warning,
    Success,
}

impl Slot {
    /// All slots in variant-declaration order (== array index).
    pub const ALL: [Slot; ROLE_COUNT] = [
        Self::Background,
        Self::BackgroundPanel,
        Self::BackgroundElement,
        Self::Text,
        Self::TextMuted,
        Self::Primary,
        Self::Border,
        Self::Error,
        Self::Warning,
        Self::Success,
    ];

    /// Exact upstream theme key for this slot.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::BackgroundPanel => "backgroundPanel",
            Self::BackgroundElement => "backgroundElement",
            Self::Text => "text",
            Self::TextMuted => "textMuted",
            Self::Primary => "primary",
            Self::Border => "border",
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Success => "success",
        }
    }

    /// Parse an upstream role name into a slot (exact keys only).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|slot| slot.name() == name)
    }
}

/// Resolved palette: one opaque `[r,g,b,a]` per slot, indexed by `Slot as usize`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    slots: [[u8; 4]; ROLE_COUNT],
}

impl Palette {
    /// Builtin dark palette: exact `packages/tui/src/theme/assets/opencode.json`
    /// `defs` values referenced by the dark variant of each core role.
    #[must_use]
    pub fn opencode_dark() -> Self {
        Self::from_table([
            0x0a0a0a, 0x141414, 0x1e1e1e, 0xeeeeee, 0x808080, 0xfab283, 0x484848, 0xe06c75,
            0xf5a742, 0x7fd88f,
        ])
    }

    /// Builtin light palette: exact light `defs` values.
    #[must_use]
    pub fn opencode_light() -> Self {
        Self::from_table([
            0xffffff, 0xfafafa, 0xf5f5f5, 0x1a1a1a, 0x8a8a8a, 0x3b7dd8, 0xb8b8b8, 0xd1383d,
            0xd68c27, 0x3d9a57,
        ])
    }

    /// Build from `0xRRGGBB` per slot in [`Slot::ALL`] order (opaque alpha).
    #[must_use]
    pub fn from_table(table: [u32; ROLE_COUNT]) -> Self {
        let mut slots = [[0u8; 4]; ROLE_COUNT];
        for (index, value) in table.iter().enumerate() {
            slots[index] = [(value >> 16) as u8, (value >> 8) as u8, *value as u8, 0xFF];
        }
        Self { slots }
    }

    /// Build from full RGBA lanes in [`Slot::ALL`] order, preserving alpha
    /// verbatim. Required by the system theme: upstream `generateSystem` sets
    /// `background` to the terminal background RGB with alpha **0**, so the
    /// terminal's own transparency shows through; forcing 0xFF would paint an
    /// opaque band over the user's terminal.
    #[must_use]
    pub fn from_rgba_table(table: [[u8; 4]; ROLE_COUNT]) -> Self {
        Self { slots: table }
    }

    /// Color for a slot.
    #[must_use]
    pub fn get(&self, slot: Slot) -> [u8; 4] {
        self.slots[slot as usize]
    }

    /// Overwrite a slot (painter override path; bounded to palette size).
    pub fn set(&mut self, slot: Slot, color: [u8; 4]) {
        self.slots[slot as usize] = color;
    }

    /// Per-palette tuple view for the painter.
    #[must_use]
    pub fn table(&self) -> [[u8; 4]; ROLE_COUNT] {
        self.slots
    }
}

// ── JSON resolution (upstream resolveColor, bounded) ──────────────────

/// Palette resolution errors, fail-closed; every variant names the failing
/// role so the operator can find the offending theme file key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteError {
    /// `defs`/`theme` is not a JSON object (`context` names which).
    NotAnObject { context: &'static str },
    /// `defs`/`theme` exceeded [`MAX_MAP_KEYS`] (`context` names which).
    TooManyKeys { context: &'static str },
    /// Key/alias name longer than [`MAX_KEY_BYTES`].
    KeyTooLong { key: String },
    /// A required core role is missing from `theme` (`slot.name()`).
    MissingRole { role: String },
    /// Role value is not hex/alias/variant.
    BadColor { role: String },
    /// Alias target absent from both `defs` and `theme`.
    AliasNotFound { role: String, name: String },
    /// Alias cycle detected through visited membership.
    AliasCycle { role: String },
    /// Alias chain deeper than [`MAX_ALIAS_DEPTH`].
    AliasTooDeep { role: String },
    /// `{dark,light}` variant lacks the selected side.
    VariantMissing { role: String, side: &'static str },
    /// V2 semantic theme document is malformed or contains a bounded
    /// reference/alias failure.
    V2Invalid { message: String },
}

impl fmt::Display for PaletteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnObject { context } => write!(f, "theme {context} is not a JSON object"),
            Self::TooManyKeys { context } => {
                write!(f, "theme {context} exceeds {MAX_MAP_KEYS} keys")
            }
            Self::KeyTooLong { key } => {
                write!(f, "theme key exceeds {MAX_KEY_BYTES} bytes: {key}")
            }
            Self::MissingRole { role } => write!(f, "theme role {role} is required but missing"),
            Self::BadColor { role } => write!(f, "theme role {role} is not a color value"),
            Self::AliasNotFound { role, name } => {
                write!(f, "theme role {role} references unknown name {name:?}")
            }
            Self::AliasCycle { role } => write!(f, "theme role {role} is part of an alias cycle"),
            Self::AliasTooDeep { role } => {
                write!(f, "theme role {role} alias chain exceeds {MAX_ALIAS_DEPTH}")
            }
            Self::VariantMissing { role, side } => {
                write!(f, "theme role {role} variant is missing its {side} color")
            }
            Self::V2Invalid { message } => write!(f, "invalid V2 theme: {message}"),
        }
    }
}

/// Bounded ergonomic view over a parsed theme asset: upstream
/// `resolveColor(defs ?? theme.theme)` semantics with explicit depth and
/// visited bounds replacing the unbounded TS `chain`.
#[derive(Clone, Copy)]
struct View<'v> {
    defs: Option<&'v Map<String, Value>>,
    theme: &'v Map<String, Value>,
    mode: ThemeMode,
}

impl<'v> View<'v> {
    /// Resolve one ColorValue (`hex` | ref | variant) for `role`.
    fn resolve(
        &self,
        role: &'v str,
        value: &'v Value,
        chain: &mut Vec<&'v str>,
    ) -> Result<[u8; 4], PaletteError> {
        match value {
            Value::String(token) => self.resolve_token(role, token, chain),
            Value::Object(variant) => {
                let side = self.mode.key();
                let picked = variant
                    .get(side)
                    .ok_or_else(|| PaletteError::VariantMissing {
                        role: role.to_owned(),
                        side,
                    })?;
                self.resolve(role, picked, chain)
            }
            _ => Err(PaletteError::BadColor {
                role: role.to_owned(),
            }),
        }
    }

    #[allow(clippy::too_many_lines)] // nothing needs legacy code references
    fn resolve_token(
        &self,
        role: &'v str,
        token: &'v str,
        chain: &mut Vec<&'v str>,
    ) -> Result<[u8; 4], PaletteError> {
        if matches!(token, "transparent" | "none") {
            return Ok([0, 0, 0, 0]);
        }
        if token.starts_with('#') {
            if token.len() > MAX_COLOR_TOKEN_BYTES {
                return Err(PaletteError::BadColor {
                    role: role.to_owned(),
                });
            }
            return parse_color(token).map_err(|_| PaletteError::BadColor {
                role: role.to_owned(),
            });
        }
        if token.len() > MAX_KEY_BYTES {
            return Err(PaletteError::BadColor {
                role: role.to_owned(),
            });
        }
        if chain.iter().any(|seen| *seen == token) {
            return Err(PaletteError::AliasCycle {
                role: role.to_owned(),
            });
        }
        if chain.len() >= MAX_ALIAS_DEPTH {
            return Err(PaletteError::AliasTooDeep {
                role: role.to_owned(),
            });
        }
        chain.push(token);
        let next = self
            .defs
            .and_then(|defs| defs.get(token))
            .or_else(|| self.theme.get(token))
            .ok_or_else(|| PaletteError::AliasNotFound {
                role: role.to_owned(),
                name: token.to_owned(),
            })?;
        self.resolve(role, next, chain)
    }
}

/// Check one table of role/def names against key bounds.
fn check_keys(table: &Map<String, Value>, context: &'static str) -> Result<(), PaletteError> {
    if table.len() > MAX_MAP_KEYS {
        return Err(PaletteError::TooManyKeys { context });
    }
    table.keys().try_for_each(|key| {
        if key.len() > MAX_KEY_BYTES {
            Err(PaletteError::KeyTooLong { key: key.clone() })
        } else {
            Ok(())
        }
    })
}

/// Resolve a palette from `defs` + `theme` JSON values (may be `Value::Null`
/// defs) for one mode. All 10 core roles must resolve; extra upstream roles
/// (diff*, markdown*, syntax*, …) are tolerated and skipped — the palette
/// surface stays exactly [`ROLE_COUNT`].
///
/// # Errors
///
/// [`PaletteError`] on every malformed, unknown-reference, unbounded or
/// missing-role input; never falls back silently.
pub fn palette_from_json<'v>(
    defs: &'v Value,
    theme: &'v Value,
    mode: ThemeMode,
) -> Result<Palette, PaletteError> {
    let defs_table = match defs {
        Value::Null => None,
        Value::Object(defs) => {
            check_keys(defs, "defs")?;
            // defs values are typed ReferenceName | hex upstream: strings only.
            defs.values().try_for_each(|value| {
                if value.is_string() {
                    Ok(())
                } else {
                    Err(PaletteError::BadColor {
                        role: "defs".to_owned(),
                    })
                }
            })?;
            Some(defs)
        }
        _ => return Err(PaletteError::NotAnObject { context: "defs" }),
    };
    let theme_table = match theme {
        Value::Object(theme) => theme,
        _ => return Err(PaletteError::NotAnObject { context: "theme" }),
    };
    check_keys(theme_table, "theme")?;
    let view = View {
        defs: defs_table,
        theme: theme_table,
        mode,
    };
    let mut out = Palette::from_table([0; ROLE_COUNT]);
    for &slot in Slot::ALL.iter() {
        let role = slot.name();
        let value = theme_table
            .get(role)
            .ok_or_else(|| PaletteError::MissingRole {
                role: role.to_owned(),
            })?;
        out.set(
            slot,
            // Capacity: role names come from Slot::name() with 'static.
            view.resolve(slot.name(), value, &mut Vec::new())?,
        );
    }
    Ok(out)
}

/// Detect a V2 semantic theme document: any document that publishes a V2
/// structural/semantic key and no legacy `theme` table. The legacy shape
/// publishes only `$schema`/`defs`/`theme`, so the two never collide. A V2
/// document that omits the shared `base` block (modes only), or that is already
/// mode-selected (upstream `selectThemeMode` merges `base` into the requested
/// mode and drops the mode/`base` keys, leaving the semantic sections at the
/// root), still routes to the V2 resolver instead of the legacy `theme` table.
fn is_v2_document(object: &Map<String, Value>) -> bool {
    if object.contains_key("theme") {
        return false;
    }
    const V2_STRUCTURAL_KEYS: [&str; 13] = [
        "base", "hue", "light", "dark", "background", "text", "border",
        "scrollbar", "categorical", "syntax", "markdown", "diff", "@dialog",
    ];
    V2_STRUCTURAL_KEYS
        .iter()
        .any(|key| object.contains_key(*key))
}

/// Resolve from a whole upstream theme asset object
/// (`{"$schema":…, "defs":{…}, "theme":{…}}` for a legacy document, or a V2
/// semantic document with `base`/mode blocks or already mode-selected).
///
/// # Errors
///
/// [`PaletteError`] when the asset shape or any core role is unusable.
pub fn palette_from_asset(asset: &Value, mode: ThemeMode) -> Result<Palette, PaletteError> {
    let object = asset.as_object().ok_or(PaletteError::NotAnObject {
        context: "theme asset",
    })?;
    if is_v2_document(object) {
        return v2_palette_from_asset(asset, mode).map(|(_, palette, _)| palette);
    }
    let defs = object.get("defs").cloned().unwrap_or(Value::Null);
    let theme = object
        .get("theme")
        .ok_or(PaletteError::NotAnObject { context: "theme" })?;
    palette_from_json(&defs, theme, mode)
}

/// Upstream V1 categorical token order (`categoricalTokens` in
/// `packages/theme/src/tui/v1-migrate.ts`).
const V1_CATEGORICAL_TOKENS: [&str; 7] =
    ["secondary", "accent", "success", "warning", "primary", "error", "info"];

/// Resolve the semantic token view for a legacy (`defs` + `theme`) document.
///
/// Upstream migrates a legacy document through `migrateV1`
/// (`packages/theme/src/tui/v1-migrate.ts`), which copies every Markdown,
/// syntax, diff, feedback and surface token from the identically named legacy
/// role. The hue scales it also synthesizes are not reproduced here: a legacy
/// literal therefore keeps its color under [`SemanticPalette::increase`] /
/// [`SemanticPalette::decrease`]. Every bundled legacy theme resolves fully.
///
/// # Errors
///
/// [`PaletteError`] when the asset is malformed or a required legacy role is
/// missing or unusable.
fn semantic_from_json(
    defs: &Value,
    theme: &Value,
    mode: ThemeMode,
) -> Result<SemanticPalette, PaletteError> {
    let defs_table = match defs {
        Value::Null => None,
        Value::Object(defs) => {
            check_keys(defs, "defs")?;
            defs.values().try_for_each(|value| {
                if value.is_string() {
                    Ok(())
                } else {
                    Err(PaletteError::BadColor {
                        role: "defs".to_owned(),
                    })
                }
            })?;
            Some(defs)
        }
        _ => return Err(PaletteError::NotAnObject { context: "defs" }),
    };
    let theme_table = match theme {
        Value::Object(theme) => theme,
        _ => return Err(PaletteError::NotAnObject { context: "theme" }),
    };
    check_keys(theme_table, "theme")?;
    let view = View {
        defs: defs_table,
        theme: theme_table,
        mode,
    };
    let role = |name: &'static str| -> Result<HueColor, PaletteError> {
        let value = theme_table
            .get(name)
            .ok_or_else(|| PaletteError::MissingRole {
                role: name.to_owned(),
            })?;
        view.resolve(name, value, &mut Vec::new())
            .map(HueColor::literal)
    };

    let background = role("background")?;
    let background_panel = role("backgroundPanel")?;
    let background_element = role("backgroundElement")?;
    let text = role("text")?;
    let text_muted = role("textMuted")?;
    let primary = role("primary")?;
    let accent = role("accent")?;
    let transparent = HueColor::literal([0, 0, 0, 0]);

    // `selectedForeground(theme, theme.primary)`.
    let selected = match theme_table.get("selectedListItemText") {
        Some(value) => view
            .resolve("selectedListItemText", value, &mut Vec::new())
            .map(HueColor::literal)?,
        None if background.rgba[3] != 0 => background.clone(),
        None => {
            let [r, g, b, _] = primary.rgba;
            let luminance =
                0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
            if luminance > 255.0 * 0.5 {
                HueColor::literal([0, 0, 0, 255])
            } else {
                HueColor::literal([255, 255, 255, 255])
            }
        }
    };

    let mut action_states = HashMap::new();
    action_states.insert("disabled".to_owned(), text_muted.clone());
    action_states.insert("hovered".to_owned(), background_panel.clone());
    action_states.insert("focused".to_owned(), primary.clone());
    action_states.insert("selected".to_owned(), transparent.clone());

    let mut categorical = Vec::new();
    let mut categorical_colors: Vec<HueColor> = Vec::new();
    for token in V1_CATEGORICAL_TOKENS {
        let color = role(token)?;
        if categorical_colors.iter().any(|seen| seen.rgba == color.rgba) {
            continue;
        }
        categorical.push(token.to_owned());
        categorical_colors.push(color);
    }

    Ok(SemanticPalette {
        background_base: background.clone(),
        background_raised_base: background_panel.clone(),
        background_raised_high: background_element,
        text_base: text,
        text_muted: text_muted.clone(),
        text_feedback_error: role("error")?,
        text_feedback_warning: role("warning")?,
        text_feedback_success: role("success")?,
        text_feedback_info: role("info")?,
        tab_interactive: role("primary")?,
        tab_attention: role("accent")?,
        background_action_primary: V2StatefulColor {
            base: transparent,
            states: action_states,
        },
        markdown: MarkdownPalette {
            code: role("markdownCode")?,
            inline_background: background,
            text: role("markdownText")?,
            heading: role("markdownHeading")?,
            link: role("markdownLink")?,
            link_text: role("markdownLinkText")?,
            block_quote: role("markdownBlockQuote")?,
            emphasis: role("markdownEmph")?,
            strong: role("markdownStrong")?,
            horizontal_rule: role("markdownHorizontalRule")?,
            list_item: role("markdownListItem")?,
            list_enumeration: role("markdownListEnumeration")?,
            image: role("markdownImage")?,
            image_text: role("markdownImageText")?,
            code_block: role("markdownCodeBlock")?,
            muted: role("textMuted")?,
        },
        syntax: SyntaxPalette {
            comment: role("syntaxComment")?,
            keyword: role("syntaxKeyword")?,
            function: role("syntaxFunction")?,
            variable: role("syntaxVariable")?,
            string: role("syntaxString")?,
            number: role("syntaxNumber")?,
            type_name: role("syntaxType")?,
            operator: role("syntaxOperator")?,
            punctuation: role("syntaxPunctuation")?,
        },
        diff: DiffPalette {
            added_text: role("diffAdded")?,
            removed_text: role("diffRemoved")?,
            context_text: role("diffContext")?,
            hunk_header_text: role("diffHunkHeader")?,
            added_background: role("diffAddedBg")?,
            removed_background: role("diffRemovedBg")?,
            context_background: role("diffContextBg")?,
            added_highlight: role("diffHighlightAdded")?,
            removed_highlight: role("diffHighlightRemoved")?,
            line_number_text: role("diffLineNumber")?,
            added_line_number_background: role("diffAddedLineNumberBg")?,
            removed_line_number_background: role("diffRemovedLineNumberBg")?,
        },
        text_action_primary_focused: selected,
        text_action_primary_disabled: text_muted.clone(),
        text_formfield_focused: primary,
        prompt: accent,
        categorical,
        categorical_colors,
        hues: HashMap::new(),
    })
}

const V2_STEPS: [u16; 9] = [100, 200, 300, 400, 500, 600, 700, 800, 900];
const V2_STATES: [&str; 5] = ["disabled", "pressed", "focused", "selected", "hovered"];
const V2_MAX_HUES: usize = 128;
/// Bounded recursive merge / reference work on a V2 document: maximum JSON
/// nesting, total tree nodes and near-serialized byte length. A document that
/// exceeds any bound fails closed before recursion can amplify it.
const V2_MAX_JSON_DEPTH: usize = 64;
const V2_MAX_DOCUMENT_NODES: usize = 16_384;
const V2_MAX_DOCUMENT_BYTES: usize = MAX_CONFIG_JSON_BYTES;
const V2_DEFAULT_ASSET: &str = include_str!("native_theme_assets/opencode-v2.json");
/// Temporary "new-designs" theme asset (upstream
/// `packages/tui/src/theme/assets/v2/opencode2.json`, imported at
/// `packages/tui/src/theme/index.ts:5` and lazily parsed as the named
/// `opencode2` document at `theme/index.ts:27-32`).
const V2_NEW_DESIGNS_ASSET: &str = include_str!("../assets/opencode2.json");
/// Full TUI syntax-rule count emitted by upstream
/// `packages/theme/src/tui/syntax.ts` `generateSyntax` (one rule per
/// `rule(...)` call, in declaration order).
pub const SYNTAX_RULE_COUNT: usize = 49;
/// Terminal palette query size (`getPalette({ size: 16 })` in
/// `packages/tui/src/context/theme.tsx`).
pub const TERMINAL_PALETTE_SIZE: u16 = 16;

/// Upstream `compileHueSteps` position arithmetic, extracted pure
/// (`packages/theme/src/tui/resolve.ts` lines 179-185): a non-finite amount
/// is a no-op (`offset = 0`), a finite amount is truncated toward zero, and
/// `position + offset` clamps into the nine published steps. Rust's float
/// `as i64` cast saturates (1e30 does not wrap), matching the JS clamp.
#[must_use]
pub fn shifted_step(step: u16, amount: f64) -> u16 {
    let position = V2_STEPS
        .iter()
        .position(|candidate| *candidate == step)
        .unwrap_or(0) as i64;
    let offset = if amount.is_finite() {
        amount.trunc() as i64
    } else {
        0
    };
    let target = position
        .saturating_add(offset)
        .clamp(0, i64::try_from(V2_STEPS.len() - 1).unwrap_or(8));
    V2_STEPS[usize::try_from(target).unwrap_or(0)]
}

/// Resolve the mode a theme document renders for a requested preference:
/// the requested mode when the document provides it, otherwise its first
/// published mode (`selectThemeMode` in
/// `packages/theme/src/tui/select.ts`). The *preference* is preserved by the
/// caller so a later dual-mode selection reuses it.
#[must_use]
pub fn select_theme_mode(available: &[ThemeMode], requested: ThemeMode) -> ThemeMode {
    if available.contains(&requested) {
        requested
    } else {
        available.first().copied().unwrap_or(requested)
    }
}


#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HueSource {
    pub hue: String,
    pub step: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HueColor {
    pub rgba: [u8; 4],
    pub provenance: Option<HueSource>,
}

impl HueColor {
    fn literal(rgba: [u8; 4]) -> Self {
        Self { rgba, provenance: None }
    }
}

/// Markdown token roles resolved from the V2 document
/// (`packages/tui/src/theme/assets/v2/opencode.json` `markdown.*`). The
/// syntax table maps `markup.*` scopes onto these, so a Markdown heading,
/// link or block quote is painted with exactly the upstream token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownPalette {
    /// Resolved upstream `markdown.code` foreground.
    pub code: HueColor,
    /// Resolved upstream `background.base` for inline raw Markdown.
    pub inline_background: HueColor,
    pub text: HueColor,
    pub heading: HueColor,
    pub link: HueColor,
    pub link_text: HueColor,
    pub block_quote: HueColor,
    pub emphasis: HueColor,
    pub strong: HueColor,
    pub horizontal_rule: HueColor,
    pub list_item: HueColor,
    pub list_enumeration: HueColor,
    pub image: HueColor,
    pub image_text: HueColor,
    pub code_block: HueColor,
    /// `text.muted` — upstream `markup.strikethrough` foreground.
    pub muted: HueColor,
}

/// The nine upstream syntax token colors (`syntax.*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxPalette {
    pub comment: HueColor,
    pub keyword: HueColor,
    pub function: HueColor,
    pub variable: HueColor,
    pub string: HueColor,
    pub number: HueColor,
    pub type_name: HueColor,
    pub operator: HueColor,
    pub punctuation: HueColor,
}

/// Diff token roles (`diff.*`). Content, hunk header, gutter and span
/// highlight are distinct tokens upstream and stay distinct here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffPalette {
    pub added_text: HueColor,
    pub removed_text: HueColor,
    pub context_text: HueColor,
    pub hunk_header_text: HueColor,
    pub added_background: HueColor,
    pub removed_background: HueColor,
    pub context_background: HueColor,
    pub added_highlight: HueColor,
    pub removed_highlight: HueColor,
    pub line_number_text: HueColor,
    pub added_line_number_background: HueColor,
    pub removed_line_number_background: HueColor,
}

/// One resolved syntax scope rule: foreground, optional background and the
/// pinned OpenTUI attribute mask (`native_ui_style::ATTR_*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxRule {
    pub scope: &'static [&'static str],
    pub foreground: HueColor,
    pub background: Option<HueColor>,
    pub attributes: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticPalette {
    pub background_base: HueColor,
    pub background_raised_base: HueColor,
    pub background_raised_high: HueColor,
    pub text_base: HueColor,
    pub text_muted: HueColor,
    pub text_feedback_error: HueColor,
    pub text_feedback_warning: HueColor,
    pub text_feedback_success: HueColor,
    /// `text.feedback.info.base` (upstream `comment.todo`/`info` color).
    pub text_feedback_info: HueColor,
    /// V2 tab status hues: interactive.200 for running and accent.200 for attention.
    pub tab_interactive: HueColor,
    pub tab_attention: HueColor,
    pub background_action_primary: V2StatefulColor,
    pub markdown: MarkdownPalette,
    /// `syntax.*` token colors.
    pub syntax: SyntaxPalette,
    /// `diff.*` token colors.
    pub diff: DiffPalette,
    /// `text.action.primary.$focused` — the inverse foreground upstream pins
    /// for `extmark.paste`.
    pub text_action_primary_focused: HueColor,
    /// `text.action.primary.$disabled` — disabled footer action foreground.
    pub text_action_primary_disabled: HueColor,
    /// `text.formfield.$focused` — the active dialog list gutter foreground.
    pub text_formfield_focused: HueColor,
    /// `hue.accent.200` — upstream's prompt-editor foreground rule.
    pub prompt: HueColor,
    /// `categorical` hue names in document order.
    pub categorical: Vec<String>,
    /// Resolved `categorical[i].200` colors, same order as
    /// [`Self::categorical`]; upstream indexes the scales directly.
    pub categorical_colors: Vec<HueColor>,
    hues: HashMap<String, Vec<HueColor>>,
}

impl SemanticPalette {
    #[must_use]
    pub fn source<'a>(&self, color: &'a HueColor) -> Option<&'a HueSource> {
        color.provenance.as_ref()
    }

    #[must_use]
    pub fn increase(&self, color: &HueColor, amount: f64) -> HueColor {
        self.shift(color, amount)
    }

    #[must_use]
    pub fn decrease(&self, color: &HueColor, amount: f64) -> HueColor {
        self.shift(color, -amount)
    }

    /// Upstream default amount (`amount = 1`) for [`Self::increase`].
    #[must_use]
    pub fn increase_default(&self, color: &HueColor) -> HueColor {
        self.increase(color, 1.0)
    }

    /// Upstream default amount (`amount = 1`) for [`Self::decrease`].
    #[must_use]
    pub fn decrease_default(&self, color: &HueColor) -> HueColor {
        self.decrease(color, 1.0)
    }

    /// Hue scale for a name (nine steps, ascending); `None` when the theme
    /// does not publish it.
    #[must_use]
    pub fn scale(&self, hue: &str) -> Option<&[HueColor]> {
        self.hues.get(hue).map(Vec::as_slice)
    }

    fn shift(&self, color: &HueColor, amount: f64) -> HueColor {
        let Some(source) = &color.provenance else { return color.clone() };
        let Some(scale) = self.hues.get(&source.hue) else { return color.clone() };
        let target = shifted_step(source.step, amount);
        let position = V2_STEPS
            .iter()
            .position(|step| *step == target)
            .unwrap_or(0);
        scale[position].clone()
    }

    /// The full upstream syntax table (`generateSyntax` in
    /// `packages/theme/src/tui/syntax.ts`), in declaration order: 49 rules
    /// covering language scopes, prompt/extmark styles, Markdown markup,
    /// diagnostics and diff lines.
    #[must_use]
    pub fn syntax_rules(&self) -> Vec<SyntaxRule> {
        use crate::native_ui_style::{
            ATTR_BOLD, ATTR_ITALIC, ATTR_UNDERLINE,
        };
        let rule = |scope: &'static [&'static str], foreground: &HueColor, background: Option<&HueColor>, attributes: u32| SyntaxRule {
            scope,
            foreground: foreground.clone(),
            background: background.cloned(),
            attributes,
        };
        let categorical = |index: usize| -> HueColor {
            self.categorical_colors
                .get(index)
                .or_else(|| self.categorical_colors.first())
                .cloned()
                .unwrap_or_else(|| HueColor::literal([0, 0, 0, 0]))
        };
        vec![
            rule(&["default"], &self.text_base, None, 0),
            rule(&["prompt"], &self.prompt, None, 0),
            rule(&["extmark.file"], &self.text_feedback_warning, None, ATTR_BOLD),
            rule(&["extmark.agent"], &categorical(0), None, ATTR_BOLD),
            rule(&["extmark.skill"], &categorical(1), None, ATTR_BOLD),
            rule(
                &["extmark.paste"],
                &self.text_action_primary_focused,
                Some(&self.text_feedback_warning),
                ATTR_BOLD,
            ),
            rule(&["comment", "comment.documentation"], &self.syntax.comment, None, ATTR_ITALIC),
            rule(
                &["string", "symbol", "character.special", "character"],
                &self.syntax.string,
                None,
                0,
            ),
            rule(&["number", "boolean", "constant", "float"], &self.syntax.number, None, 0),
            rule(
                &[
                    "keyword.return",
                    "keyword.conditional",
                    "keyword.repeat",
                    "keyword.coroutine",
                ],
                &self.syntax.keyword,
                None,
                ATTR_ITALIC,
            ),
            rule(&["keyword.type"], &self.syntax.type_name, None, ATTR_BOLD | ATTR_ITALIC),
            rule(&["keyword.function", "function.method"], &self.syntax.function, None, 0),
            rule(&["keyword"], &self.syntax.keyword, None, ATTR_ITALIC),
            rule(
                &[
                    "keyword.import",
                    "string.escape",
                    "string.regexp",
                    "tag.attribute",
                    "keyword.export",
                ],
                &self.syntax.keyword,
                None,
                0,
            ),
            rule(
                &[
                    "operator",
                    "keyword.operator",
                    "punctuation.delimiter",
                    "keyword.conditional.ternary",
                ],
                &self.syntax.operator,
                None,
                0,
            ),
            rule(
                &[
                    "variable",
                    "variable.parameter",
                    "function.method.call",
                    "function.call",
                    "property",
                    "parameter",
                    "field",
                ],
                &self.syntax.variable,
                None,
                0,
            ),
            rule(
                &["variable.member", "function", "constructor"],
                &self.syntax.function,
                None,
                0,
            ),
            rule(&["type", "module", "class", "namespace"], &self.syntax.type_name, None, 0),
            rule(&["type.definition"], &self.syntax.type_name, None, ATTR_BOLD),
            rule(&["punctuation", "punctuation.bracket"], &self.syntax.punctuation, None, 0),
            rule(
                &[
                    "variable.builtin",
                    "type.builtin",
                    "function.builtin",
                    "module.builtin",
                    "constant.builtin",
                    "variable.super",
                ],
                &self.text_feedback_error,
                None,
                0,
            ),
            rule(
                &["keyword.directive", "keyword.modifier", "keyword.exception"],
                &self.syntax.keyword,
                None,
                ATTR_ITALIC,
            ),
            rule(&["punctuation.special", "tag.delimiter"], &self.syntax.operator, None, 0),
            rule(
                &[
                    "markup.heading",
                    "markup.heading.2",
                    "markup.heading.3",
                    "markup.heading.4",
                    "markup.heading.5",
                    "markup.heading.6",
                ],
                &self.markdown.heading,
                None,
                ATTR_BOLD,
            ),
            rule(
                &["markup.heading.1"],
                &self.markdown.heading,
                None,
                ATTR_BOLD | ATTR_UNDERLINE,
            ),
            rule(&["markup.bold", "markup.strong"], &self.markdown.strong, None, ATTR_BOLD),
            rule(&["markup.italic"], &self.markdown.emphasis, None, ATTR_ITALIC),
            rule(&["markup.list"], &self.markdown.list_item, None, 0),
            rule(&["markup.quote"], &self.markdown.block_quote, None, ATTR_ITALIC),
            rule(&["markup.raw", "markup.raw.block"], &self.markdown.code, None, 0),
            rule(
                &["markup.raw.inline"],
                &self.markdown.code,
                Some(&self.markdown.inline_background),
                0,
            ),
            rule(
                &[
                    "markup.link",
                    "markup.link.url",
                    "string.special",
                    "string.special.url",
                ],
                &self.markdown.link,
                None,
                ATTR_UNDERLINE,
            ),
            rule(&["markup.link.label"], &self.markdown.link_text, None, ATTR_UNDERLINE),
            rule(&["label"], &self.markdown.link_text, None, 0),
            rule(&["spell", "nospell"], &self.text_base, None, 0),
            rule(&["markup.underline"], &self.text_base, None, ATTR_UNDERLINE),
            rule(
                &["comment.error"],
                &self.text_feedback_error,
                None,
                ATTR_ITALIC | ATTR_BOLD,
            ),
            rule(
                &["comment.warning"],
                &self.text_feedback_warning,
                None,
                ATTR_ITALIC | ATTR_BOLD,
            ),
            rule(
                &["comment.todo", "comment.note"],
                &self.text_feedback_info,
                None,
                ATTR_ITALIC | ATTR_BOLD,
            ),
            rule(&["attribute", "annotation"], &self.text_feedback_warning, None, 0),
            rule(&["tag"], &self.text_feedback_error, None, 0),
            rule(
                &["markup.strikethrough", "markup.list.unchecked", "debug"],
                &self.text_muted,
                None,
                0,
            ),
            rule(&["markup.list.checked"], &self.text_feedback_success, None, 0),
            rule(
                &["diff.plus"],
                &self.diff.added_text,
                Some(&self.diff.added_background),
                0,
            ),
            rule(
                &["diff.minus"],
                &self.diff.removed_text,
                Some(&self.diff.removed_background),
                0,
            ),
            rule(
                &["diff.delta"],
                &self.diff.context_text,
                Some(&self.diff.context_background),
                0,
            ),
            rule(&["error"], &self.text_feedback_error, None, ATTR_BOLD),
            rule(&["warning"], &self.text_feedback_warning, None, ATTR_BOLD),
            rule(&["info"], &self.text_feedback_info, None, 0),
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct V2StatefulColor {
    pub base: HueColor,
    pub states: HashMap<String, HueColor>,
}

impl V2StatefulColor {
    /// First truthy state in upstream `ActionState` order
    /// `[disabled, pressed, focused, selected, hovered]`, or `"base"`.
    #[must_use]
    pub fn active_state(&self, states: &HashMap<String, bool>) -> &'static str {
        V2_STATES
            .iter()
            .find(|name| states.get(**name).copied().unwrap_or(false))
            .copied()
            .unwrap_or("base")
    }

    #[must_use]
    pub fn state(&self, states: &HashMap<String, bool>) -> &HueColor {
        match self.states.get(self.active_state(states)) {
            Some(color) => color,
            None => &self.base,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct V2Theme {
    /// Mode actually rendered (the document's first mode when the requested
    /// one is absent).
    pub selected_mode: ThemeMode,
    /// Mode the user asked for; preserved when a one-mode document renders.
    pub requested_mode: ThemeMode,
    pub palette: Palette,
    /// Palette resolved for the contextual upstream `surface("dialog")` view
    /// (`theme/src/tui/resolve.ts:79`, `ui/dialog.tsx:44,82`). A document-level
    /// `@dialog` token override is contextualized and resolved against its own
    /// reference scope; without an override this equals [`Self::palette`].
    pub dialog: Palette,
    pub semantic: SemanticPalette,
}

/// Bound total V2 document size, tree depth, node count and per-container
/// fan-out before recursive merge/reference work. The near-serialized byte
/// count and node/depth limits are independent: a document fails closed at the
/// first bound crossed, so an adversarial input cannot amplify recursion.
fn check_v2_document_bounds(root: &Map<String, Value>) -> Result<(), PaletteError> {
    fn escaped_string_len(text: &str) -> usize {
        2 + text.chars().map(|character| match character {
            '"' | '\\' | '\u{0008}' | '\u{000c}' | '\n' | '\r' | '\t' => 2,
            character if character <= '\u{001f}' => 6,
            character => character.len_utf8(),
        }).sum::<usize>()
    }

    let invalid = |message: String| PaletteError::V2Invalid { message };
    if root.len() > MAX_MAP_KEYS {
        return Err(PaletteError::TooManyKeys { context: "v2 document" });
    }
    let mut pending = root.values().map(|value| (value, 1usize)).collect::<Vec<_>>();
    let mut node_count = 1usize;
    let mut encoded_len = 2usize;
    for key in root.keys() {
        if key.len() > MAX_KEY_BYTES {
            return Err(PaletteError::KeyTooLong { key: key.clone() });
        }
        encoded_len = encoded_len.saturating_add(escaped_string_len(key) + 1);
    }
    encoded_len = encoded_len.saturating_add(root.len().saturating_sub(1));
    while let Some((value, depth)) = pending.pop() {
        node_count = node_count.saturating_add(1);
        if node_count > V2_MAX_DOCUMENT_NODES {
            return Err(invalid("document exceeds node limit".into()));
        }
        if depth > V2_MAX_JSON_DEPTH {
            return Err(invalid("document exceeds JSON nesting limit".into()));
        }
        match value {
            Value::Object(map) => {
                if map.len() > MAX_MAP_KEYS {
                    return Err(invalid("document object exceeds key limit".into()));
                }
                encoded_len = encoded_len.saturating_add(2 + map.len().saturating_sub(1));
                for (key, child) in map {
                    if key.len() > MAX_KEY_BYTES {
                        return Err(PaletteError::KeyTooLong { key: key.clone() });
                    }
                    encoded_len = encoded_len.saturating_add(escaped_string_len(key) + 1);
                    pending.push((child, depth + 1));
                }
            }
            Value::Array(items) => {
                if items.len() > MAX_MAP_KEYS {
                    return Err(invalid("document array exceeds item limit".into()));
                }
                encoded_len = encoded_len.saturating_add(2 + items.len().saturating_sub(1));
                pending.extend(items.iter().map(|item| (item, depth + 1)));
            }
            Value::String(token) => {
                if token.len() > MAX_KEY_BYTES.max(MAX_COLOR_TOKEN_BYTES) {
                    return Err(invalid("document token exceeds size limit".into()));
                }
                encoded_len = encoded_len.saturating_add(escaped_string_len(token));
            }
            Value::Number(number) => {
                encoded_len = encoded_len.saturating_add(number.to_string().len());
            }
            Value::Bool(value) => encoded_len = encoded_len.saturating_add(if *value { 4 } else { 5 }),
            Value::Null => encoded_len = encoded_len.saturating_add(4),
        }
        if encoded_len > V2_MAX_DOCUMENT_BYTES {
            return Err(invalid(format!(
                "document exceeds {V2_MAX_DOCUMENT_BYTES} byte limit"
            )));
        }
    }
    if encoded_len > V2_MAX_DOCUMENT_BYTES {
        return Err(invalid(format!(
            "document exceeds {V2_MAX_DOCUMENT_BYTES} byte limit"
        )));
    }
    Ok(())
}

/// Select the mode a V2 document renders and merge the shared `base` block
/// with the selected mode block, applying upstream contextual action-state
/// precedence and structural expansion. A missing requested mode selects the
/// first available mode in `[light, dark]` order while preserving the request.
/// An already mode-selected document (no `light`/`dark` and no `base` key)
/// publishes the merged view directly at the root.
fn v2_select_and_merge(
    root: &Map<String, Value>,
    mode: ThemeMode,
) -> Result<(ThemeMode, Value), PaletteError> {
    let invalid = |message: String| PaletteError::V2Invalid { message };
    check_v2_document_bounds(root)?;
    let available = [ThemeMode::Light, ThemeMode::Dark]
        .into_iter()
        .filter(|candidate| root.contains_key(candidate.key()))
        .collect::<Vec<_>>();
    if available.is_empty() {
        // Upstream `selectThemeMode` merges `base` into the requested mode and
        // drops the mode/`base` keys, so the whole document IS the merged view.
        // A document that still carries `base` but no mode block is not
        // selectable and fails closed.
        if root.contains_key("base") {
            return Err(invalid("document provides no modes".into()));
        }
        let mut merged = Value::Object(root.clone());
        v2_expand_theme_tokens(&mut merged);
        return Ok((mode, merged));
    }
    for candidate in [ThemeMode::Light, ThemeMode::Dark] {
        if root.contains_key(candidate.key()) && !root[candidate.key()].is_object() {
            return Err(invalid(format!("{} mode is not an object", candidate.key())));
        }
    }
    let selected_mode = select_theme_mode(&available, mode);
    let selected = selected_mode.key();
    let base = match root.get("base") {
        None => Map::new(),
        Some(Value::Object(base)) => base.clone(),
        Some(_) => return Err(invalid("base is not an object".into())),
    };
    let selected_obj = root
        .get(selected)
        .and_then(Value::as_object)
        .ok_or_else(|| invalid("selected mode is not an object".into()))?;
    let mut merged = v2_merge(Value::Object(base.clone()), Value::Object(selected_obj.clone()));
    v2_apply_contextual_actions(&mut merged, &Value::Object(base), &Value::Object(selected_obj.clone()));
    // Upstream expands the merged document before any resolver reads it
    // (`expandTheme` runs after `selectThemeMode`'s merge; audit T06): fill the
    // derived soft-text and action/formfield-state references so `text.muted`
    // falls back to `$text.base`, `text.faint` to `$text.muted`, and
    // unspecified states to their variant base instead of failing as a missing
    // semantic role. Fill-only is idempotent (the dialog path expands again)
    // and never changes a value the document defines explicitly.
    v2_expand_theme_tokens(&mut merged);
    Ok((selected_mode, merged))
}

/// Semantic sections whose presence in the merged view means a V2 document
/// publishes the optional semantic projection. A published projection must
/// resolve completely: a broken semantic role fails the document instead of
/// silently degrading to the core palette. A document that publishes none of
/// these renders its ten core slots with `semantic: None`.
const V2_SEMANTIC_SECTIONS: [&str; 4] = ["categorical", "syntax", "markdown", "diff"];

/// Whether the merged base+selected-mode view of `asset` publishes the
/// semantic projection ([`V2_SEMANTIC_SECTIONS`]). Checked on the merged view
/// because a section may live in the shared `base` block or the selected mode.
fn v2_publishes_semantic(asset: &Value, mode: ThemeMode) -> bool {
    let Some(root) = asset.as_object() else {
        return false;
    };
    let Ok((_, merged)) = v2_select_and_merge(root, mode) else {
        return false;
    };
    merged.as_object().is_some_and(|object| {
        V2_SEMANTIC_SECTIONS
            .iter()
            .any(|key| object.contains_key(*key))
    })
}

/// Resolve only the ten core [`Slot`]s of a V2 document for `mode`, plus the
/// contextual `@dialog` palette. The optional semantic projections
/// (`syntax`/`markdown`/`diff`/`categorical`) are not required here, so a
/// document that publishes the core roles resolves even if a semantic role is
/// broken; a missing core role or a bounded reference/hue failure (including
/// inside a published `@dialog` override) fails closed.
fn v2_palette_from_asset(
    asset: &Value,
    mode: ThemeMode,
) -> Result<(ThemeMode, Palette, Palette), PaletteError> {
    let root = asset
        .as_object()
        .ok_or_else(|| PaletteError::V2Invalid { message: "document is not an object".into() })?;
    let (selected_mode, merged) = v2_select_and_merge(root, mode)?;
    let mut resolver = V2Resolver::new(merged.clone());
    resolver.compile_hues()?;
    let palette = resolver.palette()?;
    let dialog = v2_dialog_palette(&merged, palette.clone())?;
    Ok((selected_mode, palette, dialog))
}

/// Resolve one V2 theme document through the existing palette boundary,
/// including its full typed semantic projection.
pub fn v2_theme_from_asset(asset: &Value, mode: ThemeMode) -> Result<V2Theme, PaletteError> {
    let root = asset
        .as_object()
        .ok_or_else(|| PaletteError::V2Invalid { message: "document is not an object".into() })?;
    let (selected_mode, merged) = v2_select_and_merge(root, mode)?;
    let mut resolver = V2Resolver::new(merged.clone());
    resolver.compile_hues()?;
    let palette = resolver.palette()?;
    let semantic = resolver.semantic()?;
    let dialog = v2_dialog_palette(&merged, palette.clone())?;

    Ok(V2Theme { selected_mode, requested_mode: mode, palette, dialog, semantic })
}

/// Upstream `resolveExpandedTheme` publishes a reactive `surface("dialog")`
/// (`resolve.ts:79`). `expandTheme` expands the document-level `@dialog` token
/// block over the already-selected base (`expand.ts:10-15`); the override may
/// originate in the document's shared `base` because `selectThemeMode` merges
/// `base`+selected (`select.ts:16`), which the passed `merged` already reflects.
/// `contextualize` (`resolve.ts:95-107`) then merges the override and rebuilds
/// action-state precedence with the upstream chain
/// `over[key] ?? over.base ?? base[key] ?? base.base` — the `@dialog` override
/// is the surface, so its explicit state keys beat the underlying document's
/// (`surface explicit state -> surface.base -> base explicit state ->
/// base.base`). References resolve inside the contextual merged document.
/// Without an override the dialog view is the base `fallback`.
///
/// # Errors
///
/// [`PaletteError`] when the contextual document is unusable: bounded
/// reference/hue failures inside the override fail closed.
fn v2_dialog_palette(merged: &Value, fallback: Palette) -> Result<Palette, PaletteError> {
    let Some(override_tokens) = merged.get("@dialog").cloned() else {
        return Ok(fallback);
    };
    let mut context_base = merged.clone();
    if let Some(root) = context_base.as_object_mut() {
        root.remove("@dialog");
    }
    let mut contextual = v2_merge(context_base.clone(), override_tokens.clone());
    v2_expand_theme_tokens(&mut contextual);
    v2_apply_contextual_actions(&mut contextual, &context_base, &override_tokens);
    let mut dialog_resolver = V2Resolver::new(contextual);
    dialog_resolver.compile_hues()?;
    dialog_resolver.palette()
}

/// Action variants rebuilt with upstream `contextualActions` precedence.
const V2_ACTION_VARIANTS: [&str; 3] = ["primary", "secondary", "destructive"];
/// Keys rebuilt per action variant by upstream `contextualActions`.
const V2_ACTION_KEYS: [&str; 6] = ["base", "$disabled", "$pressed", "$focused", "$selected", "$hovered"];

/// Upstream `contextualActions` value chain
/// (`packages/theme/src/tui/resolve.ts`): `over[key] ?? over.base ??
/// base[key] ?? base.base`.
fn v2_state_pick(over: Option<&Value>, base: Option<&Value>, key: &str) -> Option<Value> {
    over.and_then(|value| value.get(key))
        .cloned()
        .or_else(|| over.and_then(|value| value.get("base")).cloned())
        .or_else(|| base.and_then(|value| value.get(key)).cloned())
        .or_else(|| base.and_then(|value| value.get("base")).cloned())
}

/// Rebuild `text.action` / `background.action` variant state keys with the
/// upstream `contextualActions` precedence instead of the ordinary deep merge:
/// a mode-level `base` beats a shared-`base` state key
/// (`surface[key] ?? surface.base ?? base[key] ?? base.base`). Variants defined
/// on neither layer are left untouched.
fn v2_apply_contextual_actions(merged: &mut Value, base: &Value, over: &Value) {
    let Some(root) = merged.as_object_mut() else { return };
    for surface in ["text", "background"] {
        let base_action = base.get(surface).and_then(|value| value.get("action"));
        let over_action = over.get(surface).and_then(|value| value.get("action"));
        if base_action.is_none() && over_action.is_none() {
            continue;
        }
        let surface_entry = root
            .entry(surface.to_owned())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        let Some(surface_map) = surface_entry.as_object_mut() else { continue };
        let action_entry = surface_map
            .entry("action".to_owned())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        let Some(actions) = action_entry.as_object_mut() else { continue };
        for variant in V2_ACTION_VARIANTS {
            let base_variant = base_action.and_then(|value| value.get(variant));
            let over_variant = over_action.and_then(|value| value.get(variant));
            if base_variant.is_none() && over_variant.is_none() {
                continue;
            }
            let mut entry = serde_json::Map::new();
            for key in V2_ACTION_KEYS {
                if let Some(value) = v2_state_pick(over_variant, base_variant, key) {
                    entry.insert(key.to_owned(), value);
                }
            }
            actions.insert(variant.to_owned(), Value::Object(entry));
        }
    }
}

fn v2_merge(base: Value, over: Value) -> Value {
    match (base, over) {
        (Value::Object(mut left), Value::Object(right)) => {
            for (key, value) in right { let previous = left.remove(&key).unwrap_or(Value::Null); left.insert(key, v2_merge(previous, value)); }
            Value::Object(left)
        }
        (_, value) => value,
    }
}

/// Upstream `expandTheme`/`expandTokens` (`packages/theme/src/tui/expand.ts:10-24`):
/// fill the derived action-state, formfield-state, feedback-muted and soft-text
/// references (`$…`) the resolver reads. Layout-only keys (`padding`, colors,
/// `gap`) pass through untouched. The injection is fill-only so it never
/// changes a value the document defines explicitly and is idempotent (the
/// dialog path expands again).
fn v2_expand_theme_tokens(definition: &mut Value) {
    let Some(root) = definition.as_object_mut() else { return };
    if let Some(text) = root.get_mut("text").and_then(Value::as_object_mut) {
        if !text.contains_key("muted") && text.contains_key("base") { text.insert("muted".into(), Value::String("$text.base".into())); }
        if !text.contains_key("faint") && (text.contains_key("muted") || text.contains_key("base")) { text.insert("faint".into(), Value::String("$text.muted".into())); }
        v2_expand_actions(text.get_mut("action"), "text.action");
        v2_expand_formfield(text.get_mut("formfield"), "text.formfield");
        v2_expand_feedback_muted(text.get_mut("feedback"), "text.feedback");
    }
    if let Some(background) = root.get_mut("background").and_then(Value::as_object_mut) {
        v2_expand_actions(background.get_mut("action"), "background.action");
        v2_expand_formfield(background.get_mut("formfield"), "background.formfield");
        v2_expand_feedback_muted(background.get_mut("feedback"), "background.feedback");
    }
}

/// Upstream formfield state expansion (`expand.ts` state fallback): a
/// formfield record is a single `{base, $state…}` object (unlike the three
/// action variants), and each absent `$state` gains a `$<path>.base` reference
/// when the record publishes a `base`. Fill-only: an explicit state is never
/// overridden and a record without `base` is left untouched, so a reference to
/// a state of a base-less formfield fails closed as a missing target instead
/// of inventing a color.
fn v2_expand_formfield(formfield: Option<&mut Value>, path: &str) {
    let Some(formfield) = formfield.and_then(Value::as_object_mut) else { return };
    if !formfield.contains_key("base") { return; }
    for state in V2_STATES {
        let key = format!("${state}");
        if !formfield.contains_key(&key) {
            formfield.insert(key, Value::String(format!("${path}.base")));
        }
    }
}

/// Upstream feedback muted expansion (`expand.ts`): each feedback role's
/// optional `muted` variant falls back to that role's own `base`
/// (`$text.feedback.<role>.base` / `$background.feedback.<role>.base`) when
/// the document does not publish it. Fill-only; non-object roles and roles
/// without `base` are left untouched, so an explicit muted variant wins.
fn v2_expand_feedback_muted(feedback: Option<&mut Value>, path: &str) {
    let Some(feedback) = feedback.and_then(Value::as_object_mut) else { return };
    for (role, value) in feedback.iter_mut() {
        let Some(map) = value.as_object_mut() else { continue };
        if !map.contains_key("base") { continue; }
        if !map.contains_key("muted") {
            map.insert("muted".into(), Value::String(format!("${path}.{role}.base")));
        }
    }
}

/// Upstream `expandActions` (`expand.ts:88-108`): each variant with a `base`
/// gains `$state -> $<path>.<variant>.base` references when the state key is
/// absent. Non-object additions are skipped, matching upstream's `value?.base`
/// guard.
fn v2_expand_actions(actions: Option<&mut Value>, path: &str) {
    let Some(actions) = actions.and_then(Value::as_object_mut) else { return };
    for (variant, value) in actions.iter_mut() {
        let Some(map) = value.as_object_mut() else { continue };
        if !map.contains_key("base") { continue; }
        for state in V2_STATES {
            let key = format!("${state}");
            if !map.contains_key(&key) {
                map.insert(key, Value::String(format!("${path}.{variant}.base")));
            }
        }
    }
}

struct V2Resolver {
    mode: Value,
    hues: HashMap<String, Vec<HueColor>>,
}

impl V2Resolver {
    fn new(mode: Value) -> Self { Self { mode, hues: HashMap::new() } }

    fn compile_hues(&mut self) -> Result<(), PaletteError> {
        // A document that publishes only literal core roles (no `hue` scales)
        // still resolves its palette; a `hue` key that is present but not an
        // object is malformed. A reference to a hue that is not published still
        // fails closed in `resolve_color_chain`, so this relaxation never
        // invents a color for a missing scale.
        let names = match self.mode.get("hue") {
            None => Vec::new(),
            Some(Value::Object(map)) => {
                if map.len() > V2_MAX_HUES {
                    return Err(PaletteError::TooManyKeys { context: "v2 hues" });
                }
                map.keys().cloned().collect::<Vec<_>>()
            }
            Some(_) => {
                return Err(PaletteError::V2Invalid {
                    message: "mode hue map is not an object".into(),
                });
            }
        };
        for name in names { self.resolve_hue(&name, &mut Vec::new())?; }
        Ok(())
    }

    fn resolve_hue(&mut self, name: &str, stack: &mut Vec<String>) -> Result<Vec<HueColor>, PaletteError> {
        if name.len() > MAX_KEY_BYTES {
            return Err(PaletteError::KeyTooLong { key: name.to_owned() });
        }
        if let Some(hue) = self.hues.get(name) { return Ok(hue.clone()); }
        if stack.len() >= MAX_ALIAS_DEPTH { return Err(PaletteError::V2Invalid { message: "hue alias depth exceeded".into() }); }
        if stack.iter().any(|seen| seen == name) { return Err(PaletteError::V2Invalid { message: format!("hue alias cycle at {name}") }); }
        let raw = self.mode.get("hue").and_then(|h| h.get(name)).ok_or_else(|| PaletteError::V2Invalid { message: format!("missing hue {name}") })?.clone();
        stack.push(name.to_owned());
        let values = if let Some(alias) = raw.as_str() {
            let target = alias.strip_prefix("$hue.").ok_or_else(|| PaletteError::V2Invalid { message: "invalid hue alias".into() })?;
            if target.len() > MAX_KEY_BYTES || target.contains('.') {
                return Err(PaletteError::V2Invalid { message: "invalid hue alias target".into() });
            }
            self.resolve_hue(target, stack)?.into_iter().map(|color| HueColor { rgba: color.rgba, provenance: Some(HueSource { hue: name.to_owned(), step: color.provenance.map_or(100, |p| p.step) }) }).collect()
        } else {
            let object = raw.as_object().ok_or_else(|| PaletteError::V2Invalid { message: format!("hue {name} is not an object") })?;
            if object.len() != V2_STEPS.len() { return Err(PaletteError::V2Invalid { message: format!("hue {name} must contain nine steps") }); }
            let mut values = Vec::with_capacity(V2_STEPS.len());
            for step in V2_STEPS {
                let token = object.get(&step.to_string()).and_then(Value::as_str).ok_or_else(|| PaletteError::V2Invalid { message: format!("invalid hue {name}.{step}") })?;
                let rgba = parse_color(token).map_err(|_| PaletteError::V2Invalid { message: format!("invalid hue color {name}.{step}") })?;
                values.push(HueColor { rgba, provenance: Some(HueSource { hue: name.to_owned(), step }) });
            }
            values
        };
        stack.pop();
        self.hues.insert(name.to_owned(), values.clone());
        Ok(values)
    }

    fn resolve_color(&self, value: &Value, context: &Value, depth: usize) -> Result<HueColor, PaletteError> {
        self.resolve_color_chain(value, context, depth, &mut Vec::new())
    }

    fn resolve_color_chain(
        &self,
        value: &Value,
        context: &Value,
        depth: usize,
        references: &mut Vec<String>,
    ) -> Result<HueColor, PaletteError> {
        if depth > MAX_ALIAS_DEPTH { return Err(PaletteError::V2Invalid { message: "token reference depth exceeded".into() }); }
        let token = value.as_str().ok_or_else(|| PaletteError::V2Invalid { message: "token is not a string".into() })?;
        if token.len() > MAX_KEY_BYTES.max(MAX_COLOR_TOKEN_BYTES) {
            return Err(PaletteError::V2Invalid { message: "color token exceeds size limit".into() });
        }
        if token == "transparent" { return Ok(HueColor::literal([0, 0, 0, 0])); }
        if token.starts_with('#') { return parse_color(token).map(HueColor::literal).map_err(|_| PaletteError::V2Invalid { message: "invalid hex color".into() }); }
        let target = token.strip_prefix('$').ok_or_else(|| PaletteError::V2Invalid { message: format!("invalid color token {token}") })?;
        if let Some(rest) = target.strip_prefix("hue.") {
            if let Some((name, step)) = rest.rsplit_once('.') {
                if name.len() > MAX_KEY_BYTES {
                    return Err(PaletteError::V2Invalid { message: "hue name exceeds size limit".into() });
                }
                let step: u16 = step.parse().map_err(|_| PaletteError::V2Invalid { message: "invalid hue step".into() })?;
                return V2_STEPS
                    .iter()
                    .position(|candidate| *candidate == step)
                    .and_then(|index| self.hues.get(name).and_then(|scale| scale.get(index)))
                    .cloned()
                    .ok_or_else(|| PaletteError::V2Invalid { message: format!("missing hue reference {target}") });
            }
            return Err(PaletteError::V2Invalid { message: format!("invalid hue reference {target}") });
        }
        if references.iter().any(|seen| seen == target) {
            // A repeated target inside the bounded reference chain means the
            // token reference walked back into itself: fail closed with a
            // depth-bound diagnostic (the chain is bounded by MAX_ALIAS_DEPTH).
            return Err(PaletteError::V2Invalid { message: format!("token reference depth exceeded by cycle at {target}") });
        }
        if references.len() >= MAX_ALIAS_DEPTH {
            return Err(PaletteError::V2Invalid { message: "token reference depth exceeded".into() });
        }
        let mut current = context;
        for segment in target.split('.') { current = current.get(segment).ok_or_else(|| PaletteError::V2Invalid { message: format!("missing reference {target}") })?; }
        references.push(target.to_owned());
        let result = self.resolve_color_chain(current, context, depth + 1, references);
        references.pop();
        result
    }

    fn palette(&self) -> Result<Palette, PaletteError> {
        let role = |path: &[&str]| -> Result<HueColor, PaletteError> {
            let mut value = &self.mode;
            for segment in path { value = value.get(*segment).ok_or_else(|| PaletteError::V2Invalid { message: format!("missing semantic role {}", path.join(".")) })?; }
            self.resolve_color(value, &self.mode, 0)
        };
        let mut palette = Palette::from_table([0; ROLE_COUNT]);
        for (slot, path) in [
            (Slot::Background, vec!["background", "base"]),
            (Slot::BackgroundPanel, vec!["background", "raised", "base"]),
            (Slot::BackgroundElement, vec!["background", "raised", "high"]),
            (Slot::Text, vec!["text", "base"]), (Slot::TextMuted, vec!["text", "muted"]),
            (Slot::Border, vec!["border", "base"]), (Slot::Error, vec!["text", "feedback", "error", "base"]),
            (Slot::Warning, vec!["text", "feedback", "warning", "base"]), (Slot::Success, vec!["text", "feedback", "success", "base"]),
        ] { palette.set(slot, role(&path)?.rgba); }
        palette.set(Slot::Primary, role(&["background", "action", "primary", "$focused"])?.rgba);
        Ok(palette)
    }

    fn semantic(&self) -> Result<SemanticPalette, PaletteError> {
        let get = |path: &[&str]| -> Result<HueColor, PaletteError> {
            let mut value = &self.mode;
            for segment in path { value = value.get(*segment).ok_or_else(|| PaletteError::V2Invalid { message: format!("missing semantic role {}", path.join(".")) })?; }
            self.resolve_color(value, &self.mode, 0)
        };
        let action = self.mode.get("background").and_then(|v| v.get("action")).and_then(|v| v.get("primary")).ok_or_else(|| PaletteError::V2Invalid { message: "missing primary action".into() })?;
        let base = action.get("base").ok_or_else(|| PaletteError::V2Invalid { message: "missing primary action base".into() })?;
        let mut states = HashMap::new();
        for state in V2_STATES {
            let key = format!("${state}");
            let value = action.get(&key).unwrap_or(base);
            states.insert(state.to_owned(), self.resolve_color(value, &self.mode, 0)?);
        }
        let categorical = self.mode.get("categorical").and_then(Value::as_array).ok_or_else(|| PaletteError::V2Invalid { message: "categorical list missing".into() })?.iter().map(|v| v.as_str().map(str::to_owned).ok_or_else(|| PaletteError::V2Invalid { message: "invalid categorical hue".into() })).collect::<Result<Vec<_>, _>>()?;
        // Upstream `categorical` holds hue *scales*; `generateSyntax` indexes
        // step 200 of the first two. Resolve that published step for each
        // entry, preserving document order.
        let categorical_colors = categorical
            .iter()
            .map(|name| {
                self.hues
                    .get(name)
                    .and_then(|scale| scale.get(1))
                    .cloned()
                    .ok_or_else(|| PaletteError::V2Invalid {
                        message: format!("categorical hue {name} has no 200 step"),
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let syntax = SyntaxPalette {
            comment: get(&["syntax", "comment"])?,
            keyword: get(&["syntax", "keyword"])?,
            function: get(&["syntax", "function"])?,
            variable: get(&["syntax", "variable"])?,
            string: get(&["syntax", "string"])?,
            number: get(&["syntax", "number"])?,
            type_name: get(&["syntax", "type"])?,
            operator: get(&["syntax", "operator"])?,
            punctuation: get(&["syntax", "punctuation"])?,
        };
        let diff = DiffPalette {
            added_text: get(&["diff", "text", "added"])?,
            removed_text: get(&["diff", "text", "removed"])?,
            context_text: get(&["diff", "text", "context"])?,
            hunk_header_text: get(&["diff", "text", "hunkHeader"])?,
            added_background: get(&["diff", "background", "added"])?,
            removed_background: get(&["diff", "background", "removed"])?,
            context_background: get(&["diff", "background", "context"])?,
            added_highlight: get(&["diff", "highlight", "added"])?,
            removed_highlight: get(&["diff", "highlight", "removed"])?,
            line_number_text: get(&["diff", "lineNumber", "text"])?,
            added_line_number_background: get(&["diff", "lineNumber", "background", "added"])?,
            removed_line_number_background: get(&["diff", "lineNumber", "background", "removed"])?,
        };
        let markdown = MarkdownPalette {
            code: get(&["markdown", "code"])?,
            inline_background: get(&["background", "base"])?,
            text: get(&["markdown", "text"])?,
            heading: get(&["markdown", "heading"])?,
            link: get(&["markdown", "link"])?,
            link_text: get(&["markdown", "linkText"])?,
            block_quote: get(&["markdown", "blockQuote"])?,
            emphasis: get(&["markdown", "emphasis"])?,
            strong: get(&["markdown", "strong"])?,
            horizontal_rule: get(&["markdown", "horizontalRule"])?,
            list_item: get(&["markdown", "listItem"])?,
            list_enumeration: get(&["markdown", "listEnumeration"])?,
            image: get(&["markdown", "image"])?,
            image_text: get(&["markdown", "imageText"])?,
            code_block: get(&["markdown", "codeBlock"])?,
            muted: get(&["text", "muted"])?,
        };
        Ok(SemanticPalette {
            background_base: get(&["background", "base"])?, background_raised_base: get(&["background", "raised", "base"])?, background_raised_high: get(&["background", "raised", "high"])?,
            text_base: get(&["text", "base"])?, text_muted: get(&["text", "muted"])?,
            text_feedback_error: get(&["text", "feedback", "error", "base"])?, text_feedback_warning: get(&["text", "feedback", "warning", "base"])?, text_feedback_success: get(&["text", "feedback", "success", "base"])?,
            text_feedback_info: get(&["text", "feedback", "info", "base"])?,
            tab_interactive: self.resolve_color(&Value::String("$hue.interactive.200".into()), &self.mode, 0)?,
            tab_attention: self.resolve_color(&Value::String("$hue.accent.200".into()), &self.mode, 0)?,
            background_action_primary: V2StatefulColor { base: self.resolve_color(base, &self.mode, 0)?, states },
            markdown, syntax, diff,
            text_action_primary_focused: get(&["text", "action", "primary", "$focused"])?,
            text_action_primary_disabled: get(&["text", "action", "primary", "$disabled"])
                .or_else(|_| get(&["text", "muted"]))?,
            text_formfield_focused: get(&["text", "formfield", "$focused"])
                .or_else(|_| get(&["text", "action", "primary", "$focused"]))?,
            prompt: self.resolve_color(&Value::String("$hue.accent.200".into()), &self.mode, 0)?,
            categorical, categorical_colors, hues: self.hues.clone(),
        })
    }
}

// ── Runtime theme + runtime config resolution ─────────────────────────

/// Config-shape errors for the runtime config `theme` key. The pinned
/// upstream schema (`packages/tui/src/config/index.tsx`) persists only an
/// optional string theme name; no mode field exists and none is invented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigThemeError {
    /// Config root is not a JSON object.
    RootNotObject,
    /// `theme` present but not a string.
    ThemeWrongType,
    /// `theme` name longer than [`MAX_KEY_BYTES`].
    ThemeTooLong,
}

impl fmt::Display for ConfigThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RootNotObject => write!(f, "runtime config is not a JSON object"),
            Self::ThemeWrongType => write!(f, "config key 'theme' is not a string"),
            Self::ThemeTooLong => {
                write!(f, "config key 'theme' exceeds {MAX_KEY_BYTES} bytes")
            }
        }
    }
}

/// Extract the optional theme NAME from a parsed runtime config.
///
/// # Errors
///
/// [`ConfigThemeError`] on non-object roots, non-string `theme`, or
/// unbounded names; absent `theme` (or explicit null) is `Ok(None)`.
pub fn config_theme_name(config: &Value) -> Result<Option<String>, ConfigThemeError> {
    let object = config.as_object().ok_or(ConfigThemeError::RootNotObject)?;
    match object.get("theme") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => {
            if name.len() > MAX_KEY_BYTES {
                Err(ConfigThemeError::ThemeTooLong)
            } else {
                Ok(Some(name.clone()))
            }
        }
        Some(_) => Err(ConfigThemeError::ThemeWrongType),
    }
}

/// Runtime-theme load errors. Loading reads ONLY explicitly supplied paths —

/// Experimental "new-designs" gate (upstream `config/index.tsx:383-386`
/// `useNewDesigns`: `config.data.experimental?.["new-designs"] === true`;
/// the `experimental` record schema is `config/index.tsx:247-248`). Strict
/// JSON `true`; absent, `false`, a string, or a non-object root reads as off.
#[must_use]
pub fn config_new_designs(config: &Value) -> bool {
    config
        .get("experimental")
        .and_then(Value::as_object)
        .and_then(|experimental| experimental.get("new-designs"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// `config.tabs.indicators` (`config/index.tsx:199`, default `"status"` at
/// `:336`; consumed by `session-tabs.tsx:525` as
/// `numbers={(props.indicators ?? config.tabs.indicators) === "numbers"}`).
/// Only the exact literal `"numbers"` selects the numeric column; anything
/// else (absent, `"status"`, a non-string, a non-object root) selects `Status`.
#[must_use]
pub fn config_tab_indicators(config: &Value) -> crate::native_tabs::TabIndicators {
    config
        .get("tabs")
        .and_then(Value::as_object)
        .and_then(|tabs| tabs.get("indicators"))
        .and_then(Value::as_str)
        .map_or(crate::native_tabs::TabIndicators::Status, |value| {
            if value == "numbers" {
                crate::native_tabs::TabIndicators::Numbers
            } else {
                crate::native_tabs::TabIndicators::Status
            }
        })
}

/// Whether `config.tabs.indicators` is explicitly present and valid. Used by
/// the live preference reader so an inline document that omits the key cannot
/// clobber a disk value (unlike the boolean `config_new_designs` accessor).
#[must_use]
pub fn config_tab_indicators_present(config: &Value) -> bool {
    config
        .get("tabs")
        .and_then(Value::as_object)
        .and_then(|tabs| tabs.get("indicators"))
        .is_some()
}

/// no environment probing, no user-database reads, no secret or log files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// Existing config file larger than [`MAX_CONFIG_JSON_BYTES`] bytes.
    TooLarge,
    /// Existing config file not valid UTF-8 / not valid JSON.
    InvalidJson,
    /// Config parsed but the `theme` key is unusably shaped.
    Config(ConfigThemeError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => {
                write!(f, "runtime config exceeds {MAX_CONFIG_JSON_BYTES} bytes")
            }
            Self::InvalidJson => write!(f, "runtime config is not valid UTF-8 JSON"),
            Self::Config(error) => write!(f, "{error}"),
        }
    }
}

/// Resolve the runtime theme from explicit config paths.
///
/// Semantics (lazy-last-good, fail-closed on real errors): missing or
/// unreadable paths are skipped; the first readable config that parses and
/// carries a usable `theme` name decides (currently only the builtin
/// `opencode` theme is natively available); a config that exists but is
/// unusable marks the FIRST typed error, returned when no path yields a
/// good theme. When no path contains a config at all the shipped upstream
/// default is returned — nothing is written or persisted by this loader.
///
/// # Errors
///
/// [`LoadError`] for the first bad-but-present config when none resolves.
pub fn load_runtime_theme(
    config_paths: &[&Path],
    mode: ThemeMode,
) -> Result<RuntimeTheme, LoadError> {
    let mut first_bad: Option<LoadError> = None;
    for path in config_paths {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(_) => continue, // missing/unreadable: skip, not an error
        };
        if bytes.len() > MAX_CONFIG_JSON_BYTES {
            first_bad.get_or_insert(LoadError::TooLarge);
            continue;
        }
        let config = match std::str::from_utf8(&bytes)
            .map_err(|_| ())
            .and_then(|text| serde_json::from_str::<Value>(text).map_err(|_| ()))
        {
            Ok(config) => config,
            Err(_) => {
                first_bad.get_or_insert(LoadError::InvalidJson);
                continue;
            }
        };
        match config_theme_name(&config) {
            Ok(None) => return Ok(RuntimeTheme::builtin_default(mode)),
            Ok(Some(name)) => {
                // THEME-11: upstream `context/theme.tsx:297-307`
                // `const name = sources[store.active] ? store.active : "opencode"`
                // — a name that is not in the available source set silently
                // renders the shipped `opencode` default; it is not a hard load
                // error. (`loadTheme` failing for a *known* name also falls
                // back to `opencode` at `:300-306`.) A configured `tui.theme`
                // that addresses a library/custom theme not shipped natively
                // therefore still starts, on the default palette.
                // THEME-10: the temporary `opencode2` theme enters the
                // available source set only while the "new-designs" experiment
                // gate is true (`config/index.tsx:383-386` applied through
                // `context/theme.tsx:291-294`); when off, an
                // `opencode2`-addressed config silently renders `opencode`
                // per the THEME-11 fallback above.
                return Ok(RuntimeTheme::named_gated(&name, mode, config_new_designs(&config))
                    .unwrap_or_else(|| RuntimeTheme::builtin_default(mode)));
            }
            Err(error) => {
                first_bad.get_or_insert(LoadError::Config(error));
                continue;
            }
        }
    }
    match first_bad {
        Some(error) => Err(error),
        None => Ok(RuntimeTheme::builtin_default(mode)),
    }
}

/// Resolved runtime theme: upstream theme NAME, active runtime mode, and
/// the palette resolved for that mode. Pure state; persistence of any
/// selection is owned by callers, never by this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeTheme {
    /// Theme name (config `theme` value or the shipped `opencode` default).
    pub name: String,
    /// Active mode: a runtime decision, not a persisted config field.
    pub mode: ThemeMode,
    /// Mode the user asked for. Kept when a one-mode theme renders its only
    /// mode, so selecting a dual-mode theme later reuses the preference.
    pub requested_mode: ThemeMode,
    /// Palette resolved from the theme definitions for [`Self::mode`].
    pub palette: Palette,
    /// Palette resolved for the contextual upstream `surface("dialog")` view.
    /// Equal to [`Self::palette`] for a theme without a document-level
    /// `@dialog` override; see [`V2Theme::dialog`].
    pub dialog: Palette,
    /// Semantic token view: the V2 document's own roles, or a legacy
    /// document's identical roles migrated the way upstream `migrateV1` does.
    pub semantic: Option<SemanticPalette>,
}

impl RuntimeTheme {
    /// Shipped upstream default theme (`packages/tui/src/theme/assets/
    /// opencode.json`) resolved in `mode`.
    #[must_use]
    pub fn builtin_default(mode: ThemeMode) -> Self {
        // THEME-13: the shipped native loop resolves its first-paint theme
        // through this resolver for a `system` boot. `UiPreferences::load`
        // stages the last usable palette (and the system selection) earlier in
        // the same boot; consume them here so the very first frame paints the
        // cached `system` palette with no OSC reply. Consumed once, so later
        // built-in resolutions stay the shipped default.
        if let Some(theme) = crate::native_ui_preferences::take_boot_system_theme(mode) {
            return theme;
        }
        let v2 = serde_json::from_str::<Value>(V2_DEFAULT_ASSET)
            .ok()
            .and_then(|asset| v2_theme_from_asset(&asset, mode).ok());
        let palette = v2.as_ref().map_or_else(
            || match mode { ThemeMode::Dark => Palette::opencode_dark(), ThemeMode::Light => Palette::opencode_light() },
            |theme| theme.palette,
        );
        let dialog = v2.as_ref().map_or(palette, |theme| theme.dialog);
        Self {
            name: "opencode".to_owned(),
            mode: v2.as_ref().map_or(mode, |theme| theme.selected_mode),
            requested_mode: mode,
            palette,
            dialog,
            semantic: v2.map(|theme| theme.semantic),
        }
    }

    /// Named builtin theme. Only the shipped defaults exist natively;
    /// library/custom themes enter through [`Self::from_asset`]. The
    /// temporary `opencode2` theme is gated off here (see [`Self::named_gated`]).
    #[must_use]
    pub fn named(name: &str, mode: ThemeMode) -> Option<Self> {
        Self::named_gated(name, mode, false)
    }

    /// Named builtin theme with the experimental gate applied. `opencode` is
    /// always available. The temporary `opencode2` theme
    /// (`theme/index.ts:27-32` `getOpenCode2Theme`, excluded from upstream
    /// `allThemes()`) is offered ONLY while the "new-designs" experiment is
    /// enabled (`config/index.tsx:383-386`); a name outside the available set
    /// yields `None` and the caller silently renders `opencode`
    /// (`context/theme.tsx:291-294,297-307`).
    #[must_use]
    pub fn named_gated(name: &str, mode: ThemeMode, new_designs: bool) -> Option<Self> {
        match name {
            "opencode" => Some(Self::builtin_default(mode)),
            "opencode2" if new_designs => Self::opencode2(mode),
            _ => None,
        }
    }

    /// Temporary `opencode2` "new-designs" theme: the shipped v2 document
    /// (upstream `assets/v2/opencode2.json`) resolved in `mode`, named
    /// `opencode2` like `getOpenCode2Theme` (`theme/index.ts:27-32`). `None`
    /// when the shipped asset is unusable, so the caller falls back to the
    /// `opencode` default exactly as upstream does for an unresolvable name.
    #[must_use]
    pub fn opencode2(mode: ThemeMode) -> Option<Self> {
        let asset = serde_json::from_str::<Value>(V2_NEW_DESIGNS_ASSET).ok()?;
        let resolved = v2_theme_from_asset(&asset, mode).ok()?;
        Some(Self {
            name: "opencode2".to_owned(),
            mode: resolved.selected_mode,
            requested_mode: resolved.requested_mode,
            palette: resolved.palette,
            dialog: resolved.dialog,
            semantic: Some(resolved.semantic),
        })
    }

    /// THEME-13 live `system` theme: upstream `generateSystem(palette, mode)`
    /// (`theme/system.ts` -> `SystemThemeState::system_palette`) applied over
    /// the ten native slots, named `system` (`config.theme = "system"`).
    #[must_use]
    pub fn system(palette: Palette, mode: ThemeMode) -> Self {
        Self {
            name: "system".to_owned(),
            mode,
            requested_mode: mode,
            palette: palette.clone(),
            dialog: palette,
            semantic: None,
        }
    }

    /// Build a theme from one parsed upstream theme-asset object.
    ///
    /// # Errors
    ///
    /// [`PaletteError`] when the asset shape or any core role is unusable
    /// for `mode`.
    pub fn from_asset(name: &str, asset: &Value, mode: ThemeMode) -> Result<Self, PaletteError> {
        if asset.as_object().is_some_and(is_v2_document) {
            return match v2_theme_from_asset(asset, mode) {
                Ok(resolved) => Ok(Self {
                    name: name.to_owned(),
                    mode: resolved.selected_mode,
                    requested_mode: resolved.requested_mode,
                    palette: resolved.palette,
                    dialog: resolved.dialog,
                    semantic: Some(resolved.semantic),
                }),
                Err(error) => {
                    // A document that publishes the semantic projection
                    // (`categorical`/`syntax`/`markdown`/`diff`) must resolve
                    // it completely: a broken semantic role fails closed
                    // instead of silently degrading to `semantic: None`. Only
                    // a document that publishes no semantic section renders
                    // core-only.
                    if v2_publishes_semantic(asset, mode) {
                        return Err(error);
                    }
                    let (selected_mode, palette, dialog) = v2_palette_from_asset(asset, mode)?;
                    Ok(Self {
                        name: name.to_owned(),
                        mode: selected_mode,
                        requested_mode: mode,
                        palette,
                        dialog,
                        semantic: None,
                    })
                }
            };
        }
        let object = asset.as_object().ok_or(PaletteError::NotAnObject {
            context: "theme asset",
        })?;
        let defs = object.get("defs").cloned().unwrap_or(Value::Null);
        // A legacy theme that omits optional semantic roles keeps the core
        // palette it always had instead of failing the whole load; every
        // bundled legacy theme resolves completely (see the asset test).
        let semantic = object
            .get("theme")
            .and_then(|theme| semantic_from_json(&defs, theme, mode).ok());
        let palette = palette_from_asset(asset, mode)?;
        Ok(Self {
            name: name.to_owned(),
            mode,
            requested_mode: mode,
            palette,
            dialog: palette,
            semantic,
        })
    }
}

// ── Theme selection: picker preview/cancel + mode lock (THEME-12) ─────
//
// Upstream `packages/tui/src/context/theme.tsx`:
// - init: `lock = config.theme.mode` when dark/light; `mode = lock ??
//   renderer.themeMode ?? startup`;
// - the picker previews on movement and persists only on confirmation;
//   cancel restores and persists the initial selection;
// - `handleMode` drops renderer THEME_MODE events while a lock exists;
// - a `theme.mode: "system"` declaration clears the lock (adopting the
//   renderer mode), a dark/light declaration pins it.

/// Persisted mode preference: follow the terminal, or pin one mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModePreference {
    System,
    Locked(ThemeMode),
}

impl ModePreference {
    #[must_use]
    pub fn locked_mode(self) -> Option<ThemeMode> {
        match self {
            Self::System => None,
            Self::Locked(mode) => Some(mode),
        }
    }
}

/// Persisted theme selection: name plus mode preference (mode and name are
/// distinct settings upstream).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemePreferences {
    pub name: String,
    pub mode: ModePreference,
}

/// Runtime selection state machine. Pure: persistence is the caller's job,
/// using the returned [`ThemePreferences`] values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeController {
    persisted: ThemePreferences,
    active: String,
    mode: ThemeMode,
    lock: Option<ThemeMode>,
    startup: ThemeMode,
    picking: Option<ThemePreferences>,
}

impl ThemeController {
    /// Initialise exactly like upstream: the lock wins, then the renderer
    /// mode, then the startup mode.
    #[must_use]
    pub fn new(
        preferences: ThemePreferences,
        renderer_mode: Option<ThemeMode>,
        startup: ThemeMode,
    ) -> Self {
        let lock = preferences.mode.locked_mode();
        let mode = lock.or(renderer_mode).unwrap_or(startup);
        Self {
            active: preferences.name.clone(),
            persisted: preferences,
            mode,
            lock,
            startup,
            picking: None,
        }
    }

    #[must_use]
    pub fn persisted(&self) -> &ThemePreferences {
        &self.persisted
    }

    #[must_use]
    pub fn active_name(&self) -> &str {
        &self.active
    }

    #[must_use]
    pub fn mode(&self) -> ThemeMode {
        self.mode
    }

    #[must_use]
    pub fn mode_locked(&self) -> bool {
        self.lock.is_some()
    }

    /// Picker movement: preview AND persist immediately, mirroring upstream
    /// `dialog-theme-list.tsx:32-37` (`onMove` -> `themes.set`) whose
    /// `context/theme.tsx:341-349` `set` writes `configState.update`
    /// straight away. The first preview snapshots the pre-picker selection
    /// for [`Self::cancel_pick`].
    pub fn preview(&mut self, name: &str) {
        if self.picking.is_none() {
            self.picking = Some(self.persisted.clone());
        }
        self.active = name.to_owned();
        self.persisted.name = name.to_owned();
    }

    /// Picker confirmation: persist the previewed selection.
    pub fn confirm_pick(&mut self) -> ThemePreferences {
        self.picking = None;
        self.persisted.name = self.active.clone();
        self.persisted.clone()
    }

    /// Picker cancellation: restore AND persist the initial selection.
    pub fn cancel_pick(&mut self) -> ThemePreferences {
        if let Some(initial) = self.picking.take() {
            self.persisted = initial;
            self.active = self.persisted.name.clone();
        }
        self.persisted.clone()
    }

    /// Direct selection (non-picker): persist the name immediately.
    pub fn set_theme(&mut self, name: &str) -> ThemePreferences {
        self.active = name.to_owned();
        self.persisted.name = name.to_owned();
        self.persisted.clone()
    }

    /// Pin a mode (theme picker/`theme.mode: "dark"|"light"`). Returns the
    /// persisted preference; callers that must not persist (config reload
    /// applying an existing declaration) can ignore it.
    pub fn lock_mode(&mut self, mode: ThemeMode) -> ThemePreferences {
        self.lock = Some(mode);
        self.mode = mode;
        self.persisted.mode = ModePreference::Locked(mode);
        self.persisted.clone()
    }

    /// `setMode(requested)`: refuses modes the theme does not publish.
    pub fn set_mode_if_supported(
        &mut self,
        requested: ThemeMode,
        available: &[ThemeMode],
    ) -> Option<ThemePreferences> {
        if !available.contains(&requested) {
            return None;
        }
        Some(self.lock_mode(requested))
    }

    /// Release the lock (`theme.mode: "system"`): adopt the renderer mode,
    /// otherwise keep the current mode.
    pub fn unlock_mode(&mut self, renderer_mode: Option<ThemeMode>) -> ThemePreferences {
        self.lock = None;
        self.mode = renderer_mode.unwrap_or(self.mode);
        self.persisted.mode = ModePreference::System;
        self.persisted.clone()
    }

    /// Renderer THEME_MODE event. Ignored while locked; otherwise applies the
    /// new mode without persisting it.
    pub fn on_renderer_mode(&mut self, mode: ThemeMode) -> bool {
        if self.lock.is_some() {
            return false;
        }
        self.mode = mode;
        true
    }

    /// Declared `theme.mode` value from config: `"dark"`/`"light"` pin,
    /// `"system"` frees. Unknown values change nothing (validated upstream).
    pub fn on_declared_mode(&mut self, declared: &str, renderer_mode: Option<ThemeMode>) -> bool {
        match declared {
            "dark" => {
                self.lock = Some(ThemeMode::Dark);
                self.mode = ThemeMode::Dark;
                self.persisted.mode = ModePreference::Locked(ThemeMode::Dark);
                true
            }
            "light" => {
                self.lock = Some(ThemeMode::Light);
                self.mode = ThemeMode::Light;
                self.persisted.mode = ModePreference::Locked(ThemeMode::Light);
                true
            }
            "system" => {
                self.lock = None;
                self.mode = renderer_mode.unwrap_or(self.mode);
                self.persisted.mode = ModePreference::System;
                true
            }
            _ => false,
        }
    }

    /// Startup mode retained for cold-start fallbacks.
    #[must_use]
    pub fn startup_mode(&self) -> ThemeMode {
        self.startup
    }
}

/// THEME-12: the live theme picker. Wraps [`ThemeController`] with the exact
/// transition the live loop performs for each key, so the live
/// preview/cancel/confirm sequence is exercised by a focused test rather than
/// only by the controller's own test. The live loop owns loading and
/// persisting; this decides *which* theme name to apply for each key
/// (`dialog-theme-list.tsx:32-37` -> `context/theme.tsx:341-349`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemePicker {
    controller: ThemeController,
}

impl ThemePicker {
    /// Open the picker, snapshotting the pre-picker selection for cancel.
    #[must_use]
    pub fn open(
        preferences: ThemePreferences,
        renderer: Option<ThemeMode>,
        startup: ThemeMode,
    ) -> Self {
        Self {
            controller: ThemeController::new(preferences, renderer, startup),
        }
    }

    /// Movement: preview AND persist, mirroring upstream `onMove` ->
    /// `themes.set`. Returns the name the live loop must apply.
    pub fn on_move(&mut self, name: &str) -> String {
        self.controller.preview(name);
        self.controller.active_name().to_owned()
    }

    /// Esc: restore AND persist the pre-open selection. Returns the name the
    /// live loop must apply.
    pub fn on_cancel(&mut self) -> String {
        self.controller.cancel_pick().name
    }

    /// Enter: persist the previewed selection. Returns the confirmed name.
    pub fn on_confirm(&mut self) -> String {
        self.controller.confirm_pick().name
    }

    #[must_use]
    pub fn active_name(&self) -> &str {
        self.controller.active_name()
    }
}

// ── System theme cold start / probe (THEME-13) ────────────────────────
//
// Upstream `packages/tui/src/context/theme.tsx` + `theme/system.ts`:
// first paint uses the cached usable palette or the built-in fallback;
// palette queries begin only after paint, request 16 colors, never run
// concurrently, and queue at most one follow-up. Mode inference uses the
// *default background only*; `generateSystem` sets background RGB with
// alpha 0 so terminal transparency survives.

/// Terminal palette reply (`TerminalColors` upstream).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalPalette {
    pub default_foreground: Option<[u8; 4]>,
    pub default_background: Option<[u8; 4]>,
    pub palette: Vec<[u8; 4]>,
}

impl TerminalPalette {
    /// Bounded constructor: at most [`TERMINAL_PALETTE_SIZE`] slots.
    #[must_use]
    pub fn new(
        default_foreground: Option<[u8; 4]>,
        default_background: Option<[u8; 4]>,
        palette: Vec<[u8; 4]>,
    ) -> Self {
        Self {
            default_foreground,
            default_background,
            palette: palette
                .into_iter()
                .take(usize::from(TERMINAL_PALETTE_SIZE))
                .collect(),
        }
    }

    /// `usablePalette`: a background source (default or slot 0) AND a
    /// foreground source (default or slot 7) must exist.
    #[must_use]
    pub fn usable(&self) -> bool {
        (self.default_background.is_some() || self.palette.first().is_some())
            && (self.default_foreground.is_some() || self.palette.get(7).is_some())
    }

    #[must_use]
    pub fn background(&self) -> Option<[u8; 4]> {
        self.default_background.or_else(|| self.palette.first().copied())
    }

    #[must_use]
    pub fn foreground(&self) -> Option<[u8; 4]> {
        self.default_foreground.or_else(|| self.palette.get(7).copied())
    }

    /// `terminalMode`: luminance of the DEFAULT BACKGROUND only. Slot 0 is
    /// never used to infer the mode.
    #[must_use]
    pub fn mode(&self) -> Option<ThemeMode> {
        self.default_background
            .map(|background| terminal_mode(background[0], background[1], background[2]))
    }

    /// `generateSystem(colors, mode)` projected onto the ten native slots.
    /// Background keeps alpha 0; raised grays and muted text are derived from
    /// the terminal background exactly like upstream.
    #[must_use]
    pub fn system_palette(&self, mode: ThemeMode) -> Option<Palette> {
        let background = self.background()?;
        let foreground = self.foreground()?;
        let is_dark = mode == ThemeMode::Dark;
        let grays = gray_scale(background, is_dark);
        let muted = muted_text_color(background, is_dark);
        let ansi = |index: usize| -> [u8; 4] {
            self.palette
                .get(index)
                .copied()
                .unwrap_or_else(|| ansi_to_rgba(index))
        };
        let transparent = [background[0], background[1], background[2], 0];
        let mut table = [[0u8; 4]; ROLE_COUNT];
        for slot in Slot::ALL {
            table[slot as usize] = match slot {
                Slot::Background => transparent,
                Slot::BackgroundPanel => grays[2],
                Slot::BackgroundElement => grays[3],
                Slot::Text => foreground,
                Slot::TextMuted => muted,
                // primary/accent = cyan, error = red, warning = yellow,
                // success = green (upstream ansiColors).
                Slot::Primary => ansi(6),
                Slot::Border => grays[7],
                Slot::Error => ansi(1),
                Slot::Warning => ansi(3),
                Slot::Success => ansi(2),
            };
        }
        Some(Palette::from_rgba_table(table))
    }

    /// THEME-13: normalize to the full cache shape (foreground/background +
    /// all 16 indexed slots). Missing slots use the bounded ANSI defaults the
    /// painter would apply anyway, so a persisted/replayed value always carries
    /// every slot. Already-present slots (including alpha 0) stay verbatim.
    #[must_use]
    pub fn padded_to_full(self) -> Self {
        let mut palette = self.palette;
        while palette.len() < usize::from(TERMINAL_PALETTE_SIZE) {
            palette.push(ansi_to_rgba(palette.len()));
        }
        Self {
            default_foreground: self.default_foreground,
            default_background: self.default_background,
            palette,
        }
    }

    /// THEME-13: build a palette from decoded terminal replies. OSC 4 indexed
    /// colors are placed at their actual `0..16` index (out-of-range indexes
    /// are ignored); any genuinely missing slot uses the bounded ANSI default.
    #[must_use]
    pub fn from_osc_replies(
        default_foreground: Option<[u8; 4]>,
        default_background: Option<[u8; 4]>,
        indexed: &[(u16, [u8; 4])],
    ) -> Self {
        let mut slots: Vec<Option<[u8; 4]>> = vec![None; usize::from(TERMINAL_PALETTE_SIZE)];
        for &(index, color) in indexed {
            if let Some(slot) = slots.get_mut(usize::from(index)) {
                *slot = Some(color);
            }
        }
        let palette = slots
            .into_iter()
            .enumerate()
            .map(|(index, slot)| slot.unwrap_or_else(|| ansi_to_rgba(index)))
            .collect();
        Self {
            default_foreground,
            default_background,
            palette,
        }
    }

    /// THEME-13: encode the cache value beside `theme_mode`. Exactly the
    /// foreground/background/16-slot shape is written; alpha is preserved.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let color = |value: Option<[u8; 4]>| match value {
            Some([r, g, b, a]) => serde_json::json!([r, g, b, a]),
            None => Value::Null,
        };
        let palette = self
            .palette
            .iter()
            .map(|&[r, g, b, a]| serde_json::json!([r, g, b, a]))
            .collect::<Vec<_>>();
        serde_json::json!({
            "foreground": color(self.default_foreground),
            "background": color(self.default_background),
            "palette": palette,
        })
    }

    /// THEME-13: strict, fail-closed decode of a cached palette. Any unknown
    /// key, non-object root, non-integer/out-of-range channel, null slot, or
    /// more than 16 slots is refused, so a corrupt/hostile persisted value
    /// never drives first paint.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let object = value.as_object().ok_or("palette must be an object")?;
        if object.len() != 3
            || !object.contains_key("foreground")
            || !object.contains_key("background")
            || !object.contains_key("palette")
        {
            return Err("palette must carry exactly foreground/background/palette".into());
        }
        let color = |key: &str| -> Result<Option<[u8; 4]>, String> {
            match object.get(key).expect("key presence checked above") {
                Value::Null => Ok(None),
                Value::Array(items) => {
                    let mut out = [0u8; 4];
                    if items.len() != 4 {
                        return Err(format!("{key} must have exactly 4 channels"));
                    }
                    for (index, item) in items.iter().enumerate() {
                        let channel = item.as_u64().ok_or("color channels must be integers")?;
                        if channel > 255 {
                            return Err("color channel out of range".into());
                        }
                        out[index] = channel as u8;
                    }
                    Ok(Some(out))
                }
                _ => Err(format!("{key} must be null or a 4-channel array")),
            }
        };
        let default_foreground = color("foreground")?;
        let default_background = color("background")?;
        let slots = object
            .get("palette")
            .and_then(Value::as_array)
            .ok_or("palette must be an array")?;
        if slots.len() > usize::from(TERMINAL_PALETTE_SIZE) {
            return Err("at most 16 palette slots".into());
        }
        let mut palette = Vec::with_capacity(slots.len());
        for slot in slots {
            let items = slot.as_array().ok_or("palette slots cannot be null")?;
            if items.len() != 4 {
                return Err("palette slot must have exactly 4 channels".into());
            }
            let mut color = [0u8; 4];
            for (index, item) in items.iter().enumerate() {
                let channel = item.as_u64().ok_or("color channels must be integers")?;
                if channel > 255 {
                    return Err("color channel out of range".into());
                }
                color[index] = channel as u8;
            }
            palette.push(color);
        }
        Ok(Self {
            default_foreground,
            default_background,
            palette,
        })
    }
}

/// THEME-13: the OSC query frame emitted after first paint: OSC 10/11 for the
/// default foreground/background followed by OSC 4;0..15 for the indexed
/// colors (`getPalette({ size: 16 })` upstream). Never emitted before paint.
///
/// NOTE: the shipped `tui_entry.rs` loop still emits its OSC 10/11-only
/// `system_palette_query_frame` and applies replies with
/// `TerminalPalette::new(fg, bg, Vec::new())`. Wiring this frame and
/// [`SystemThemeState::palette_osc4_reply`] into that loop (plus decoding OSC 4
/// in `native_input_decoder.rs`) is required for the terminal's real 16 indexed
/// colors and is outside this package's write grant; until then a fresh
/// install caches bounded ANSI-placeholder slots for 0..15.
#[must_use]
pub fn osc_palette_query_frame() -> Vec<u8> {
    let mut frame = Vec::with_capacity(96);
    frame.extend_from_slice(b"\x1b]10;?\x07\x1b]11;?\x07");
    for index in 0..TERMINAL_PALETTE_SIZE {
        frame.extend_from_slice(format!("\x1b]4;{index};?\x07").as_bytes());
    }
    frame
}

/// Probe state machine outcomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// Nothing started (before first paint, already probing, or no queued work).
    Idle,
    /// A 16-color query was started; call [`SystemThemeState::palette_reply`]
    /// or [`SystemThemeState::probe_failed`] when it settles.
    Started,
    /// A reply was applied.
    Usable,
    /// A reply was unusable and was ignored.
    Unusable,
}

/// Cold-start/palette-reply state for the `system` theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemThemeState {
    mode: ThemeMode,
    lock: Option<ThemeMode>,
    palette: Option<TerminalPalette>,
    after_paint: bool,
    probing: bool,
    queued: bool,
    startup: ThemeMode,
    /// THEME-13: client state file (`kv.json`, holding `theme_mode`). When set,
    /// every `Usable` reply is persisted here as the last usable palette for
    /// the next cold start. Attached by [`Self::with_cache_path`] or, for the
    /// shipped `cold_start(None, ..)` seam, resolved from the client state path
    /// that `UiPreferences::load` registered earlier in the same boot.
    cache_path: Option<PathBuf>,
}

impl SystemThemeState {
    /// Cold start: never blocks. Uses the cached palette when usable,
    /// otherwise the caller renders the built-in `opencode` fallback.
    ///
    /// THEME-13 keeps two disjoint seams independent:
    /// - `cold_start(Some(cached), ..)` is self-contained: the caller already
    ///   resolved the palette and owns where a later `Usable` reply is written
    ///   (normally by attaching the file with [`Self::with_cache_path`]).
    /// - `cold_start(None, ..)` is the shipped native-loop seam. It resolves
    ///   both the cache and its write-back path from the client state file that
    ///   `UiPreferences::load` registered earlier that same boot. On a thread
    ///   that never loaded preferences the behavior is unchanged.
    ///
    /// An unusable cache fails closed to the built-in `opencode` fallback, and
    /// no OSC query starts before [`Self::after_paint`].
    #[must_use]
    pub fn cold_start(
        cached: Option<TerminalPalette>,
        lock: Option<ThemeMode>,
        startup: ThemeMode,
    ) -> Self {
        let (cached, cache_path) = match cached {
            Some(explicit) => (Some(explicit), None),
            None => {
                let path = crate::native_ui_preferences::active_state_path();
                let cached = path.as_ref().and_then(|path| {
                    crate::native_ui_preferences::UiPreferences::cached_terminal_palette(path)
                });
                (cached, path)
            }
        };
        // An unusable cache fails closed to the built-in `opencode` fallback.
        let palette = cached.filter(TerminalPalette::usable);
        let inferred = palette.as_ref().and_then(TerminalPalette::mode);
        Self {
            mode: lock.or(inferred).unwrap_or(startup),
            lock,
            palette,
            after_paint: false,
            probing: false,
            queued: false,
            startup,
            cache_path,
        }
    }

    /// THEME-13: attach the client state file that holds `theme_mode`. When
    /// set, every `Usable` reply writes the real foreground/background/indexed
    /// palette back beside `theme_mode`, so the next cold start paints from it.
    /// Persistence is best-effort and never blocks painting.
    #[must_use]
    pub fn with_cache_path(mut self, path: PathBuf) -> Self {
        self.cache_path = Some(path);
        self
    }

    #[must_use]
    pub fn mode(&self) -> ThemeMode {
        self.mode
    }

    #[must_use]
    pub fn locked(&self) -> bool {
        self.lock.is_some()
    }

    /// System palette for the current mode; `None` means "render opencode".
    #[must_use]
    pub fn system_theme(&self) -> Option<Palette> {
        self.palette
            .as_ref()
            .and_then(|palette| palette.system_palette(self.mode))
    }

    /// Whether first paint must use the built-in fallback.
    #[must_use]
    pub fn uses_fallback(&self) -> bool {
        self.system_theme().is_none()
    }

    #[must_use]
    pub fn cached(&self) -> Option<&TerminalPalette> {
        self.palette.as_ref()
    }

    /// First paint completed: palette queries may now start.
    pub fn after_paint(&mut self) -> ProbeOutcome {
        self.after_paint = true;
        self.request_probe()
    }

    /// Request a probe. Queues one follow-up while another query is running
    /// and never starts a second concurrent query.
    pub fn request_probe(&mut self) -> ProbeOutcome {
        self.queued = true;
        if !self.after_paint || self.probing {
            return ProbeOutcome::Idle;
        }
        self.queued = false;
        self.probing = true;
        ProbeOutcome::Started
    }

    /// Apply a palette reply. An unusable reply is ignored; a queued refresh
    /// starts immediately afterwards (upstream `finally` behaviour).
    ///
    /// THEME-13: a shipping OSC 10/11-only reply reports just the default
    /// foreground/background. Real indexed slots already held (from a cache or
    /// an OSC 4 batch) are retained rather than erased, missing slots are
    /// normalized with the bounded ANSI defaults, and the resulting full
    /// palette is persisted beside `theme_mode` for the next cold start.
    pub fn palette_reply(&mut self, colors: TerminalPalette) -> ProbeOutcome {
        self.probing = false;
        if !colors.usable() {
            return self.settle();
        }
        let colors = match self.palette.as_ref() {
            Some(previous) if previous.palette.len() > colors.palette.len() => {
                let mut slots = colors.palette.clone();
                slots.extend(previous.palette.iter().skip(slots.len()).copied());
                TerminalPalette::new(
                    colors.default_foreground,
                    colors.default_background,
                    slots,
                )
            }
            _ => colors,
        };
        let colors = colors.padded_to_full();
        let inferred = colors.mode();
        self.mode = self.lock.or(inferred).unwrap_or(self.mode);
        // THEME-13: a `Usable` reply becomes the last usable palette for the
        // next cold start. Best-effort: the live palette still updates when the
        // state file is unavailable.
        if let Some(path) = self.cache_path.as_deref() {
            let _ = crate::native_ui_preferences::UiPreferences::persist_terminal_palette(
                path, &colors,
            );
        }
        self.palette = Some(colors);
        match self.settle() {
            ProbeOutcome::Idle => ProbeOutcome::Usable,
            ProbeOutcome::Started => ProbeOutcome::Started,
            other => other,
        }
    }

    /// THEME-13: apply a combined OSC 10/11 + OSC 4 reply batch. Indexed
    /// colors are placed at their actual 0..16 slots before flowing through
    /// [`Self::palette_reply`], so mode inference, the live system theme and
    /// the next-boot cache all use the terminal's real colors. Indexes outside
    /// 0..16 are ignored.
    ///
    /// NOTE: the shipped loop currently calls [`Self::palette_reply`] with an
    /// OSC 10/11-only palette; wiring this batch entry point to a decoded OSC 4
    /// reply lives in `tui_entry.rs`/`native_input_decoder.rs` (outside this
    /// package's write grant).
    pub fn palette_osc4_reply(
        &mut self,
        foreground: Option<[u8; 4]>,
        background: Option<[u8; 4]>,
        indexed: &[(u16, [u8; 4])],
    ) -> ProbeOutcome {
        self.palette_reply(TerminalPalette::from_osc_replies(
            foreground,
            background,
            indexed,
        ))
    }

    /// The query failed/aborted: clear the in-flight flag, honour any queue.
    pub fn probe_failed(&mut self) -> ProbeOutcome {
        self.probing = false;
        self.settle()
    }

    fn settle(&mut self) -> ProbeOutcome {
        if self.queued {
            self.queued = false;
            if self.after_paint {
                self.probing = true;
                return ProbeOutcome::Started;
            }
        }
        ProbeOutcome::Idle
    }

    /// Renderer THEME_MODE event: ignored while mode-locked.
    pub fn on_renderer_mode(&mut self, mode: ThemeMode) -> bool {
        if self.lock.is_some() {
            return false;
        }
        self.mode = mode;
        true
    }

    /// Recognised terminal theme notifications (`DCS ?997;1n` / `?997;2n`)
    /// refresh the palette; anything else is not ours.
    pub fn on_theme_notification(&mut self, sequence: &str) -> bool {
        if sequence != "\x1b[?997;1n" && sequence != "\x1b[?997;2n" {
            return false;
        }
        let _ = self.request_probe();
        true
    }

    #[must_use]
    pub fn startup_mode(&self) -> ThemeMode {
        self.startup
    }
}

/// Upstream `generateGrayScale` (`theme/system.ts`), 1-based indices 1..=12.
fn gray_scale(background: [u8; 4], is_dark: bool) -> [ [u8; 4]; 13] {
    let bg = [
        f64::from(background[0]),
        f64::from(background[1]),
        f64::from(background[2]),
    ];
    let luminance = 0.299 * bg[0] + 0.587 * bg[1] + 0.114 * bg[2];
    let mut grays = [[0u8; 4]; 13];
    for index in 1..=12 {
        let factor = f64::from(index) / 12.0;
        let channels = if is_dark && luminance < 10.0 {
            let gray = (factor * 0.4 * 255.0).floor();
            [gray, gray, gray]
        } else if !is_dark && luminance > 245.0 {
            let gray = (255.0 - factor * 0.4 * 255.0).floor();
            [gray, gray, gray]
        } else if luminance == 0.0 {
            // Light mode on a black background: the ratio is undefined; the
            // upstream clamp keeps the derived channels at 0.
            [0.0, 0.0, 0.0]
        } else {
            let next = if is_dark {
                luminance + (255.0 - luminance) * factor * 0.4
            } else {
                luminance * (1.0 - factor * 0.4)
            };
            let ratio = next / luminance;
            [
                (bg[0] * ratio).clamp(0.0, 255.0).floor(),
                (bg[1] * ratio).clamp(0.0, 255.0).floor(),
                (bg[2] * ratio).clamp(0.0, 255.0).floor(),
            ]
        };
        grays[usize::try_from(index).unwrap_or(0)] = [
            channels[0] as u8,
            channels[1] as u8,
            channels[2] as u8,
            0xFF,
        ];
    }
    grays
}

/// Upstream `generateMutedTextColor`.
fn muted_text_color(background: [u8; 4], is_dark: bool) -> [u8; 4] {
    let luminance = 0.299 * f64::from(background[0])
        + 0.587 * f64::from(background[1])
        + 0.114 * f64::from(background[2]);
    let gray = if is_dark {
        if luminance < 10.0 {
            180.0
        } else {
            (160.0 + luminance * 0.3).floor().min(200.0)
        }
    } else if luminance > 245.0 {
        75.0
    } else {
        (100.0 - (255.0 - luminance) * 0.2).floor().max(60.0)
    };
    let gray = gray as u8;
    [gray, gray, gray, 0xFF]
}

/// Upstream `ansiToRgba` fallback for slots the terminal did not report.
#[must_use]
pub fn ansi_to_rgba(code: usize) -> [u8; 4] {
    const ANSI16: [u32; 16] = [
        0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xc0c0c0,
        0x808080, 0xff0000, 0x00ff00, 0xffff00, 0x0000ff, 0xff00ff, 0x00ffff, 0xffffff,
    ];
    if code < 16 {
        let value = ANSI16[code];
        return [(value >> 16) as u8, (value >> 8) as u8, value as u8, 0xFF];
    }
    if code < 232 {
        let index = code - 16;
        let b = index % 6;
        let g = (index / 6) % 6;
        let r = index / 36;
        let value = |x: usize| if x == 0 { 0u8 } else { (x * 40 + 55) as u8 };
        return [value(r), value(g), value(b), 0xFF];
    }
    if code < 256 {
        let gray = ((code - 232) * 10 + 8) as u8;
        return [gray, gray, gray, 0xFF];
    }
    [0, 0, 0, 0xFF]
}

// ── Syntax-style lifecycle during streaming (THEME-14) ────────────────
//
// Upstream `createSyntaxStyleMemo` (`context/theme.tsx`): the replaced style
// joins a `retained` set and is destroyed only after `renderer.idle()`
// resolves, so a queued frame cannot reference freed native memory. This
// arena is the same rule for the Rust bridge: `install` never drops the
// previous value while frames are in flight.

/// Owns the current syntax style plus every replaced style whose release is
/// pending renderer idleness.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyntaxStyleArena<T> {
    current: Option<T>,
    retained: Vec<T>,
    frames_in_flight: u32,
    release_pending: bool,
}

impl<T> SyntaxStyleArena<T> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            current: None,
            retained: Vec::new(),
            frames_in_flight: 0,
            release_pending: false,
        }
    }

    #[must_use]
    pub fn current(&self) -> Option<&T> {
        self.current.as_ref()
    }

    /// Styles retained until the renderer is idle (replaced but not freed).
    #[must_use]
    pub fn retained_count(&self) -> usize {
        self.retained.len()
    }

    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.frames_in_flight == 0
    }

    pub fn begin_frame(&mut self) {
        self.frames_in_flight = self.frames_in_flight.saturating_add(1);
    }

    /// End a frame. Drains pending releases only when the last in-flight
    /// frame has finished, mirroring `renderer.idle()`.
    pub fn end_frame(&mut self) -> usize {
        self.frames_in_flight = self.frames_in_flight.saturating_sub(1);
        if self.frames_in_flight == 0 {
            return self.release_idle();
        }
        0
    }

    /// Install a replacement style. The previous style is retained, never
    /// dropped here; it is freed by [`Self::release_idle`].
    pub fn install(&mut self, style: T) -> &T {
        if let Some(previous) = self.current.replace(style) {
            self.retained.push(previous);
            self.release_pending = true;
        }
        self.current.as_ref().expect("just installed")
    }

    /// Renderer became idle: free retained styles. Refuses while any frame is
    /// still in flight, so a queued frame can never observe a freed style.
    pub fn release_idle(&mut self) -> usize {
        if self.frames_in_flight > 0 || !self.release_pending {
            return 0;
        }
        let released = self.retained.len();
        self.retained.clear();
        self.release_pending = false;
        released
    }

    /// Drop the arena (shutdown): current plus retained are released
    /// together; callers must ensure the renderer is idle first.
    pub fn shutdown(&mut self) -> usize {
        let released = self.retained.len() + usize::from(self.current.is_some());
        self.retained.clear();
        self.current = None;
        self.release_pending = false;
        released
    }
}

// ── Cursor resolution (THEME-15) ──────────────────────────────────────
//
// Upstream: `tui.cursor` accepts style block|underline|line|default and
// blinking; when the object exists its defaults are `block` and `true`,
// when it is absent OpenTUI receives `undefined` (terminal setting
// preserved). The composer passes `cursorColor={theme.text.base}`; the
// disabled cursor uses `background.raised.base`. The color is taken from the
// theme token directly — never composited with the prompt background.

/// Cursor shapes accepted by `tui.cursor.style`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Underline,
    Line,
    /// `"default"`: preserve the terminal's own cursor setting.
    Default,
}

impl CursorShape {
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "block" => Some(Self::Block),
            "underline" => Some(Self::Underline),
            "line" => Some(Self::Line),
            "default" => Some(Self::Default),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Underline => "underline",
            Self::Line => "line",
            Self::Default => "default",
        }
    }

    /// `CursorStyleOptions.style` wire value for OpenTUI's native ABI. Mirrors
    /// the OpenTUI `CursorStyle` enum order (`terminal.zig:90-95`) and the TS
    /// `CURSOR_STYLE_TO_ID = { block: 0, line: 1, underline: 2, default: 3 }`
    /// (`zig.ts:280`) the renderer forwards through `setCursorStyleOptions`.
    #[must_use]
    pub const fn wire_style(self) -> u8 {
        match self {
            Self::Block => 0,
            Self::Line => 1,
            Self::Underline => 2,
            Self::Default => 3,
        }
    }
}

/// Errors from the `tui.cursor` config object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorConfigError {
    NotAnObject,
    StyleNotString,
    UnknownStyle,
    BlinkingNotBool,
}

impl fmt::Display for CursorConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnObject => write!(f, "cursor configuration is not an object"),
            Self::StyleNotString => write!(f, "cursor.style is not a string"),
            Self::UnknownStyle => write!(f, "cursor.style must be block, underline, line or default"),
            Self::BlinkingNotBool => write!(f, "cursor.blinking is not a boolean"),
        }
    }
}

/// Resolved cursor configuration. `block` + blinking is the documented
/// default when the object is present but a field is absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorConfig {
    pub style: CursorShape,
    pub blinking: bool,
}

impl CursorConfig {
    #[must_use]
    pub const fn new(style: CursorShape, blinking: bool) -> Self {
        Self { style, blinking }
    }

    /// Default used when `tui.cursor` is present with no fields.
    pub const DEFAULT: Self = Self::new(CursorShape::Block, true);

    /// Parse the optional `tui.cursor` value. `Null`/absent is `Ok(None)`
    /// (OpenTUI receives `undefined`); unknown styles fail closed.
    ///
    /// # Errors
    ///
    /// [`CursorConfigError`] on malformed shapes.
    pub fn from_json(value: &Value) -> Result<Option<Self>, CursorConfigError> {
        match value {
            Value::Null => Ok(None),
            Value::Object(object) => {
                let style = match object.get("style") {
                    None => CursorShape::Block,
                    Some(Value::String(name)) => {
                        CursorShape::parse(name).ok_or(CursorConfigError::UnknownStyle)?
                    }
                    Some(_) => return Err(CursorConfigError::StyleNotString),
                };
                let blinking = match object.get("blinking") {
                    None => true,
                    Some(Value::Bool(value)) => *value,
                    Some(_) => return Err(CursorConfigError::BlinkingNotBool),
                };
                Ok(Some(Self { style, blinking }))
            }
            _ => Err(CursorConfigError::NotAnObject),
        }
    }
}

/// Cursor-relevant component state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorState {
    pub focused: bool,
    pub disabled: bool,
}

/// Painted cursor: visibility, shape, blink and an explicit color lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorRender {
    pub visible: bool,
    pub shape: CursorShape,
    pub blinking: bool,
    pub color: [u8; 4],
}

/// Resolve the composer cursor from configuration + theme. An absent config
/// renders `default` without a blink override; color is `text.base` when
/// enabled and `background.raised.base` when disabled, independent of the
/// prompt surface behind it.
#[must_use]
pub fn resolve_cursor(
    config: Option<CursorConfig>,
    theme: &SemanticPalette,
    state: CursorState,
) -> CursorRender {
    let config = config.unwrap_or(CursorConfig::new(CursorShape::Default, false));
    CursorRender {
        visible: state.focused,
        shape: config.style,
        blinking: config.blinking,
        color: if state.disabled {
            theme.background_raised_base.rgba
        } else {
            theme.text_base.rgba
        },
    }
}

/// Forwarding decision for OpenTUI's `setCursorStyleOptions` (THEME-14).
///
/// Returns `(style, blinking, color)`. `style`/`blinking` are `None` when
/// `tui.cursor` is absent: upstream only assigns `input.cursorStyle` when
/// `config.cursor` exists (`prompt/index.tsx:354-356`), so the renderer keeps
/// the terminal's current shape/blink (the ABI's `255` "no change" sentinel).
/// When the object is present they carry the resolved style id
/// ([`CursorShape::wire_style`]) and blink. `color` is always forwarded because
/// upstream sets `cursorColor` unconditionally to `text.base`, or
/// `background.raised.base` when the composer is disabled.
#[must_use]
pub fn cursor_wire(
    config: Option<CursorConfig>,
    theme: &SemanticPalette,
    state: CursorState,
) -> (Option<u8>, Option<bool>, [u8; 4]) {
    let rendered = resolve_cursor(config, theme, state);
    match config {
        Some(_) => (
            Some(rendered.shape.wire_style()),
            Some(rendered.blinking),
            rendered.color,
        ),
        None => (None, None, rendered.color),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hex(token: &str) -> [u8; 4] {
        parse_color(token).expect("test hex token")    }

    // ── source-over compositing (upstream dialog alpha 150 / sidebar 70)

    #[test]
    fn source_over_dim_alpha150_yields_4_on_base_10() {
        let out = source_over([10, 10, 10, 255], [0, 0, 0, OVERLAY_DIALOG_ALPHA]);
        assert_eq!(out, [4, 4, 4, 255]);
        let dimmed = dim([10, 10, 10, 255], OVERLAY_DIALOG_ALPHA);
        assert_eq!(dimmed, out);
    }

    #[test]
    fn source_over_sidebar_alpha70_yields_7_on_base_10() {
        let out = source_over([10, 10, 10, 255], [0, 0, 0, OVERLAY_SIDEBAR_ALPHA]);
        assert_eq!(out, [7, 7, 7, 255]);
    }

    #[test]
    fn source_over_opaque_overlay_full_replace() {
        let out = source_over([1, 2, 3, 255], [9, 9, 9, 255]);
        assert_eq!(out, [9, 9, 9, 255]);
    }

    #[test]
    fn source_over_transparent_overlay_passthrough() {
        let out = source_over([5, 5, 5, 255], [7, 7, 7, 0]);
        assert_eq!(out, [5, 5, 5, 255]);
    }

    #[test]
    fn source_over_semi_both_alpha_composites() {
        // base black 128, overlay red 128: out_a = 0.5 + 0.5*0.5 = 0.75 → 192;
        // r = 255*0.5/0.75 → 170.25 → 170 (Math.round parity).
        let out = source_over([0, 0, 0, 128], [255, 0, 0, 128]);
        assert_eq!(out, [170, 0, 0, 192]);
    }

    #[test]
    fn source_over_transparent_base_transparent_stack() {
        let out = source_over([5, 5, 5, 0], [7, 7, 7, 0]);
        assert_eq!(out, [0, 0, 0, 0]);
    }

    // ── hex forms (upstream ColorValue hex strings)

    #[test]
    fn hex_rgb_short_doubles() {
        assert_eq!(hex("#fab"), [255, 170, 187, 255]);
    }

    #[test]
    fn hex_rgba_short_doubles_alpha() {
        assert_eq!(hex("#fab1"), [255, 170, 187, 17]);
    }

    #[test]
    fn hex_rrggbb_opaque() {
        assert_eq!(hex("#fa0055"), [250, 0, 85, 255]);
    }

    #[test]
    fn hex_rrggbbaa_alpha() {
        assert_eq!(hex("#fa005540"), [250, 0, 85, 64]);
    }

    #[test]
    fn hex_errors_are_typed() {
        assert_eq!(parse_color("123456"), Err(HexError::MissingHash));
        assert_eq!(parse_color(""), Err(HexError::MissingHash));
        assert_eq!(parse_color("#12345"), Err(HexError::BadLength));
        assert_eq!(parse_color("#112233445"), Err(HexError::BadLength));
        assert_eq!(parse_color("#GG0000"), Err(HexError::BadDigit { pos: 1 }));
        assert_eq!(parse_color("#12345G"), Err(HexError::BadDigit { pos: 6 }));
    }

    // ── builtins (exact opencode.json defs values)

    #[test]
    fn builtin_dark_matches_upstream_asset_values() {
        let palette = Palette::opencode_dark();
        assert_eq!(palette.get(Slot::Background), hex("#0a0a0a"));
        assert_eq!(palette.get(Slot::BackgroundPanel), hex("#141414"));
        assert_eq!(palette.get(Slot::BackgroundElement), hex("#1e1e1e"));
        assert_eq!(palette.get(Slot::Text), hex("#eeeeee"));
        assert_eq!(palette.get(Slot::TextMuted), hex("#808080"));
        assert_eq!(palette.get(Slot::Primary), hex("#fab283"));
        assert_eq!(palette.get(Slot::Border), hex("#484848"));
        assert_eq!(palette.get(Slot::Error), hex("#e06c75"));
        assert_eq!(palette.get(Slot::Warning), hex("#f5a742"));
        assert_eq!(palette.get(Slot::Success), hex("#7fd88f"));
        assert!(palette.table().iter().all(|c| c[3] == 0xFF));
    }

    #[test]
    fn builtin_light_matches_upstream_asset_values() {
        let palette = Palette::opencode_light();
        assert_eq!(palette.get(Slot::Background), hex("#ffffff"));
        assert_eq!(palette.get(Slot::BackgroundPanel), hex("#fafafa"));
        assert_eq!(palette.get(Slot::BackgroundElement), hex("#f5f5f5"));
        assert_eq!(palette.get(Slot::Text), hex("#1a1a1a"));
        assert_eq!(palette.get(Slot::TextMuted), hex("#8a8a8a"));
        assert_eq!(palette.get(Slot::Primary), hex("#3b7dd8"));
        assert_eq!(palette.get(Slot::Border), hex("#b8b8b8"));
        assert_eq!(palette.get(Slot::Error), hex("#d1383d"));
        assert_eq!(palette.get(Slot::Warning), hex("#d68c27"));
        assert_eq!(palette.get(Slot::Success), hex("#3d9a57"));
        assert_ne!(Palette::opencode_light(), Palette::opencode_dark());
    }

    #[test]
    fn slot_names_roundtrip_exact_upstream_keys() {
        for slot in Slot::ALL {
            assert_eq!(Slot::parse(slot.name()), Some(slot));
        }
        assert_eq!(Slot::parse("textMuted"), Some(Slot::TextMuted));
        assert_eq!(Slot::parse("backgroundPanel"), Some(Slot::BackgroundPanel));
        assert_eq!(Slot::parse("diffAdded"), None);
        assert_eq!(Slot::parse("text_muted"), None); // exact upstream keys only
    }

    // ── JSON resolution (upstream resolveColor semantics, bounded)

    fn base_theme() -> Map<String, Value> {
        let mut map = Map::new();
        for slot in Slot::ALL {
            map.insert(slot.name().to_owned(), json!("#101010"));
        }
        map
    }

    #[test]
    fn asset_shape_resolves_to_builtin_for_both_modes() {
        // Fixture mirrors the real opencode.json shape: defs + variant theme
        // with one extra non-core role ("secondary"), which must be tolerated.
        let asset = json!({
            "$schema": "https://opencode.ai/theme.json",
            "defs": {
                "darkStep1": "#0a0a0a", "darkStep2": "#141414",
                "darkStep3": "#1e1e1e", "darkStep7": "#484848",
                "darkStep9": "#fab283", "darkStep11": "#808080",
                "darkStep12": "#eeeeee", "darkRed": "#e06c75",
                "darkOrange": "#f5a742", "darkGreen": "#7fd88f",
                "darkSecondary": "#5c9cf5",
                "lightStep1": "#ffffff", "lightStep2": "#fafafa",
                "lightStep3": "#f5f5f5", "lightStep7": "#b8b8b8",
                "lightStep9": "#3b7dd8", "lightStep11": "#8a8a8a",
                "lightStep12": "#1a1a1a", "lightRed": "#d1383d",
                "lightOrange": "#d68c27", "lightGreen": "#3d9a57",
                "lightSecondary": "#7b5bb6"
            },
            "theme": {
                "primary":       { "dark": "darkStep9",  "light": "lightStep9" },
                "error":         { "dark": "darkRed",    "light": "lightRed" },
                "warning":       { "dark": "darkOrange", "light": "lightOrange" },
                "success":       { "dark": "darkGreen",  "light": "lightGreen" },
                "info":          { "dark": "darkStep11", "light": "lightStep11" },
                "text":          { "dark": "darkStep12", "light": "lightStep12" },
                "textMuted":     { "dark": "darkStep11", "light": "lightStep11" },
                "background":    { "dark": "darkStep1",  "light": "lightStep1" },
                "backgroundPanel":    { "dark": "darkStep2", "light": "lightStep2" },
                "backgroundElement":  { "dark": "darkStep3", "light": "lightStep3" },
                "border":        { "dark": "darkStep7",  "light": "lightStep7" },
                "secondary":     { "dark": "darkSecondary", "light": "lightSecondary" }
            }
        });
        let dark = palette_from_asset(&asset, ThemeMode::Dark).expect("dark resolves");
        assert_eq!(dark, Palette::opencode_dark());
        let light = palette_from_asset(&asset, ThemeMode::Light).expect("light resolves");
        assert_eq!(light, Palette::opencode_light());
    }

    #[test]
    fn alias_walks_defs_then_role_variant() {
        let defs = json!({ "e1": "e2" });
        let mut theme = base_theme();
        theme.insert(
            "background".to_owned(),
            json!({ "dark": "#112233", "light": "#445566" }),
        );
        theme.insert("e2".to_owned(), json!("background"));
        theme.insert("text".to_owned(), json!("e1"));
        let dark = palette_from_json(&defs, &Value::Object(theme.clone()), ThemeMode::Dark)
            .expect("dark alias chain");
        assert_eq!(dark.get(Slot::Text), [0x11, 0x22, 0x33, 255]);
        let light = palette_from_json(&defs, &Value::Object(theme), ThemeMode::Light)
            .expect("light alias chain");
        assert_eq!(light.get(Slot::Text), [0x44, 0x55, 0x66, 255]);
    }

    #[test]
    fn alias_cycle_is_detected() {
        let mut theme = base_theme();
        theme.insert("background".to_owned(), json!("backgroundPanel"));
        theme.insert("backgroundPanel".to_owned(), json!("background"));
        let error = palette_from_json(&Value::Null, &Value::Object(theme), ThemeMode::Dark)
            .expect_err("cycle must fail closed");
        assert_eq!(
            error,
            PaletteError::AliasCycle {
                role: "background".to_owned()
            }
        );
    }

    #[test]
    fn alias_chain_is_bounded_at_depth_32() {
        let mut defs = Map::new();
        for i in 0..40 {
            defs.insert(format!("chain{i}"), json!(format!("chain{}", i + 1)));
        }
        let mut theme = base_theme();
        theme.insert("text".to_owned(), json!("chain0"));
        let error = palette_from_json(&Value::Object(defs), &Value::Object(theme), ThemeMode::Dark)
            .expect_err("deep chain must fail closed");
        assert_eq!(
            error,
            PaletteError::AliasTooDeep {
                role: "text".to_owned()
            }
        );
    }

    #[test]
    fn alias_to_unknown_name_fails_closed() {
        let mut theme = base_theme();
        theme.insert("text".to_owned(), json!("nowhere"));
        let error = palette_from_json(&Value::Null, &Value::Object(theme), ThemeMode::Dark)
            .expect_err("unknown alias must fail closed");
        assert_eq!(
            error,
            PaletteError::AliasNotFound {
                role: "text".to_owned(),
                name: "nowhere".to_owned()
            }
        );
    }

    #[test]
    fn oversized_hex_token_is_bad_color() {
        let mut theme = base_theme();
        theme.insert("text".to_owned(), json!("#112233445"));
        let error = palette_from_json(&Value::Null, &Value::Object(theme), ThemeMode::Dark)
            .expect_err("over-long token must fail closed");
        assert_eq!(
            error,
            PaletteError::BadColor {
                role: "text".to_owned()
            }
        );
    }

    #[test]
    fn variant_missing_selected_side_fails_closed() {
        let mut theme = base_theme();
        theme.insert("background".to_owned(), json!({ "dark": "#000000" }));
        assert!(
            palette_from_json(&Value::Null, &Value::Object(theme.clone()), ThemeMode::Dark).is_ok()
        );
        let error = palette_from_json(&Value::Null, &Value::Object(theme), ThemeMode::Light)
            .expect_err("missing light side");
        assert_eq!(
            error,
            PaletteError::VariantMissing {
                role: "background".to_owned(),
                side: "light"
            }
        );
    }

    #[test]
    fn non_color_role_value_fails_closed() {
        let mut theme = base_theme();
        theme.insert("text".to_owned(), json!(5));
        assert!(matches!(
            palette_from_json(&Value::Null, &Value::Object(theme), ThemeMode::Dark),
            Err(PaletteError::BadColor { .. })
        ));
    }

    #[test]
    fn missing_core_role_fails_closed() {
        let mut theme = base_theme();
        theme.remove("primary");
        assert!(matches!(
            palette_from_json(&Value::Null, &Value::Object(theme), ThemeMode::Dark),
            Err(PaletteError::MissingRole { .. })
        ));
    }

    #[test]
    fn too_many_theme_keys_fails_closed() {
        let mut theme = Map::new();
        for i in 0..(MAX_MAP_KEYS + 2) {
            theme.insert(format!("role{i}"), json!("#101010"));
        }
        assert_eq!(
            palette_from_json(&Value::Null, &Value::Object(theme), ThemeMode::Dark),
            Err(PaletteError::TooManyKeys { context: "theme" })
        );
    }

    #[test]
    fn oversized_key_fails_closed() {
        let mut theme = base_theme();
        theme.insert("x".repeat(MAX_KEY_BYTES + 1), json!("#101010"));
        assert!(matches!(
            palette_from_json(&Value::Null, &Value::Object(theme), ThemeMode::Dark),
            Err(PaletteError::KeyTooLong { .. })
        ));
    }

    #[test]
    fn non_string_defs_value_fails_closed() {
        let defs = json!({ "broken": 5 });
        let error = palette_from_json(&defs, &Value::Object(base_theme()), ThemeMode::Dark)
            .expect_err("defs values are strings upstream");
        assert_eq!(
            error,
            PaletteError::BadColor {
                role: "defs".to_owned()
            }
        );
    }

    // ── runtime mode selection (upstream terminalMode)

    #[test]
    fn terminal_mode_luma_boundaries() {
        assert_eq!(terminal_mode(10, 10, 10), ThemeMode::Dark);
        assert_eq!(terminal_mode(230, 230, 230), ThemeMode::Light);
        // 128: lum/255 = 0.5019… > 0.5 → light; 127 → 0.4980… → dark.
        assert_eq!(terminal_mode(128, 128, 128), ThemeMode::Light);
        assert_eq!(terminal_mode(127, 127, 127), ThemeMode::Dark);
    }

    // ── config key + loader

    #[test]
    fn config_theme_name_shapes() {
        assert_eq!(config_theme_name(&json!({})), Ok(None));
        assert_eq!(
            config_theme_name(&json!({ "theme": "ayu" })),
            Ok(Some("ayu".to_owned()))
        );
        assert_eq!(config_theme_name(&json!({ "theme": null })), Ok(None));
        assert_eq!(
            config_theme_name(&json!({ "theme": 5 })),
            Err(ConfigThemeError::ThemeWrongType)
        );
        assert_eq!(
            config_theme_name(&json!({ "theme": "x".repeat(MAX_KEY_BYTES + 1) })),
            Err(ConfigThemeError::ThemeTooLong)
        );
        assert_eq!(
            config_theme_name(&json!("not-an-object")),
            Err(ConfigThemeError::RootNotObject)
        );
    }

    fn scratch_dir(tag: usize) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oc2-native-theme-runtime-{}-{tag}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir); // leftover from an old run
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    #[test]
    fn loader_missing_paths_default_to_shipped_theme() {
        let missing = scratch_dir(1).join("absent.json");
        let theme = load_runtime_theme(&[&missing], ThemeMode::Dark).expect("default theme");
        assert_eq!(theme, RuntimeTheme::builtin_default(ThemeMode::Dark));
        assert_eq!(theme.name, "opencode");
    }

    #[test]
    fn loader_reads_explicit_config_theme_name() {
        let dir = scratch_dir(2);
        let path = dir.join("tui.json");
        std::fs::write(&path, r#"{"theme":"opencode"}"#).expect("write config");
        let theme = load_runtime_theme(&[&path], ThemeMode::Light).expect("valid config");
        assert_eq!(theme, RuntimeTheme::builtin_default(ThemeMode::Light));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn loader_unknown_theme_name_falls_back_to_opencode() {
        let dir = scratch_dir(3);
        let path = dir.join("tui.json");
        std::fs::write(&path, r#"{"theme":"not-a-theme"}"#).expect("write config");
        // THEME-11: upstream `context/theme.tsx:297-307` resolves an unknown
        // name to the shipped `opencode` default rather than failing closed.
        assert_eq!(
            load_runtime_theme(&[&path], ThemeMode::Dark),
            Ok(RuntimeTheme::builtin_default(ThemeMode::Dark))
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn loader_invalid_json_is_typed_error() {
        let dir = scratch_dir(4);
        let path = dir.join("tui.json");
        std::fs::write(&path, "{oops").expect("write config");
        assert_eq!(
            load_runtime_theme(&[&path], ThemeMode::Dark),
            Err(LoadError::InvalidJson)
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn loader_good_path_after_bad_path_wins() {
        let dir = scratch_dir(5);
        let bad = dir.join("bad.json");
        let good = dir.join("good.json");
        std::fs::write(&bad, "{oops").expect("write bad config");
        std::fs::write(&good, r#"{"theme":"opencode"}"#).expect("write good config");
        let theme = load_runtime_theme(&[&bad, &good], ThemeMode::Dark);
        assert_eq!(theme, Ok(RuntimeTheme::builtin_default(ThemeMode::Dark)));
        let _ = std::fs::remove_file(&bad);
        let _ = std::fs::remove_file(&good);
        let _ = std::fs::remove_dir(&dir);
    }

// ── genuine-V2 semantic fixtures (M02 F1–F6 + V3, additive; the frozen legacy
// tests above stay byte-identical to canonical). Oracle authority: pinned
// upstream 450e7b92412c780a7b5a75226bb8d49aaca24e22 — schema.ts ActionState
// order and StatefulColorDefinition keys; resolve.ts statefulColor/state(),
// contextualActions, compileHueSteps; shipped asset
// packages/tui/src/theme/assets/v2/opencode.json. The frozen helper `hex` above
// is reused (M02's identical helper is not redeclared).

fn dark_semantic() -> SemanticPalette {
    RuntimeTheme::builtin_default(ThemeMode::Dark)
        .semantic
        .expect("shipped V2 asset attaches semantic once $focused key is fixed")
}

fn hue_entry(semantic: &SemanticPalette, hue: &str, step: u16) -> HueColor {
    let index = (step / 100 - 1) as usize;
    semantic.hues.get(hue).expect("hue scale present")[index].clone()
}


#[test]
fn dialog_text_state_tokens_remain_distinct_from_core_slots() {
    let mut document: Value = serde_json::from_str(V2_DEFAULT_ASSET).expect("shipped asset parses");
    document["dark"]["text"]["formfield"]["$focused"] = json!("#123456");
    document["dark"]["text"]["action"]["primary"]["$disabled"] = json!("#654321");
    let theme = RuntimeTheme::from_asset("distinct-dialog-text", &document, ThemeMode::Dark)
        .expect("custom V2 theme resolves");
    let semantic = theme.semantic.expect("semantic tokens resolve");
    assert_eq!(semantic.text_formfield_focused.rgba, hex("#123456"));
    assert_eq!(semantic.text_action_primary_disabled.rgba, hex("#654321"));
    assert_ne!(semantic.text_formfield_focused.rgba, theme.palette.get(Slot::Primary));
    assert_ne!(semantic.text_action_primary_disabled.rgba, theme.palette.get(Slot::TextMuted));
}

fn state_on(keys: &[&str]) -> HashMap<String, bool> {
    keys.iter().map(|key| ((*key).to_owned(), true)).collect()
}

// ── F1: semantic != None and genuine-V2 document resolves end-to-end ──────

#[test]
fn f1_builtin_default_dark_has_semantic_projection() {
    let semantic = dark_semantic();
    // V17 prerequisite: dark background.raised.base = neutral.700 = #141414.
    assert_eq!(
        semantic.background_raised_base,
        HueColor {
            rgba: hex("#141414"),
            provenance: Some(HueSource {
                hue: "neutral".to_owned(),
                step: 700
            })
        }
    );
}

#[test]
fn f1_shipped_v2_asset_resolves_via_from_asset() {
    let asset: Value =
        serde_json::from_str(include_str!("../assets/opencode-v2.json"))
            .expect("shipped asset parses");
    let dark = RuntimeTheme::from_asset("opencode-v2", &asset, ThemeMode::Dark)
        .expect("genuine V2 document must resolve ($focused key)");
    assert!(dark.semantic.is_some(), "semantic must not be silently None");
    assert_eq!(dark.palette.get(Slot::Warning), hex("#f5a742"));
    assert_eq!(dark.palette.get(Slot::Primary), hex("#fab283"));
    let light = RuntimeTheme::from_asset("opencode-v2", &asset, ThemeMode::Light)
        .expect("light mode resolves");
    assert!(light.semantic.is_some());
    assert_eq!(light.palette.get(Slot::Warning), hex("#d68c27"));
    assert_eq!(light.palette.get(Slot::Primary), hex("#3b7dd8"));
}

// ── THEME-06: contextual `@dialog` surface ────────────────────────────────

/// Upstream `resolveExpandedTheme` publishes `views.dialog` from
/// `contextualize(base, definition["@dialog"])` (`resolve.ts:79,95-107`) and
/// `selectThemeMode` merges the document `base`+selected (`select.ts:16`), so
/// the shipped `@dialog` lives in the shared `base`. Its `background.base`
/// override must resolve against the merged view (not be emptied) and stay
/// distinct from the root background; a document without `@dialog` falls back
/// to the base palette.
#[test]
fn theme06_dialog_surface_resolves_contextual_base_and_falls_back() {
    let asset: Value = serde_json::from_str(include_str!("../assets/opencode-v2.json"))
        .expect("shipped asset parses");
    let dark = RuntimeTheme::from_asset("opencode-v2", &asset, ThemeMode::Dark)
        .expect("dark resolves");
    assert_eq!(dark.palette.get(Slot::Background), hex("#0a0a0a"));
    assert_eq!(
        dark.dialog.get(Slot::Background),
        hex("#141414"),
        "dialog background.base resolves to $background.raised.base, not the root background"
    );
    assert_ne!(dark.dialog.get(Slot::Background), dark.palette.get(Slot::Background));

    let light = RuntimeTheme::from_asset("opencode-v2", &asset, ThemeMode::Light)
        .expect("light resolves");
    assert_eq!(light.palette.get(Slot::Background), hex("#ffffff"));
    assert_eq!(light.dialog.get(Slot::Background), hex("#fafafa"));

    // No `@dialog` override → the dialog view falls back to the base view.
    let mut without = asset.clone();
    if let Some(base) = without.get_mut("base").and_then(Value::as_object_mut) {
        base.remove("@dialog");
    }
    let no_dialog = RuntimeTheme::from_asset("opencode-v2", &without, ThemeMode::Dark)
        .expect("document without @dialog resolves");
    assert_eq!(no_dialog.dialog.get(Slot::Background), no_dialog.palette.get(Slot::Background));
}

// ── F2: alias identity (V4/V12/V13/V14/V15) ────────────────────────────────

#[test]
fn f2_alias_identity_distinct_provenance_at_equal_value() {
    let semantic = dark_semantic();
    let neutral = hue_entry(&semantic, "neutral", 700);
    let gray = hue_entry(&semantic, "gray", 700);
    assert_eq!(neutral.rgba, hex("#141414"));
    assert_eq!(gray.rgba, neutral.rgba, "alias copies are value-equal");
    // Identity oracle: value-equal but distinct provenance (upstream WeakMap
    // registers each scale's own entries; alias clones are separate keys).
    assert_eq!(
        semantic.source(&neutral),
        Some(&HueSource {
            hue: "neutral".to_owned(),
            step: 700
        })
    );
    assert_eq!(
        semantic.source(&gray),
        Some(&HueSource {
            hue: "gray".to_owned(),
            step: 700
        })
    );
}

#[test]
fn f2_alias_shift_stays_in_alias_scale() {
    let semantic = dark_semantic();
    let neutral = hue_entry(&semantic, "neutral", 700);
    let gray = hue_entry(&semantic, "gray", 700);
    // V13: result carries the ALIAS name, never "gray".
    assert_eq!(
        semantic.decrease(&neutral, 1.0).provenance,
        Some(HueSource {
            hue: "neutral".to_owned(),
            step: 600
        })
    );
    // V15: gray.700 never conflated with neutral.700.
    assert_eq!(
        semantic.decrease(&gray, 1.0).provenance,
        Some(HueSource {
            hue: "gray".to_owned(),
            step: 600
        })
    );
}

#[test]
fn f2_untracked_literal_passthrough() {
    let semantic = dark_semantic();
    // V4/V14: value-equal hand-made literal has NO provenance -> identity map
    // miss -> returned unchanged, source() = None.
    let lit = HueColor {
        rgba: hex("#141414"),
        provenance: None,
    };
    assert_eq!(semantic.decrease(&lit, 1.0), lit);
    assert_eq!(semantic.increase(&lit, 5.0), lit);
    assert_eq!(semantic.source(&lit), None);
}

// ── F3: shift amount arithmetic (V5–V11, V16, V7–V9) ───────────────────────

#[test]
fn f3_shift_truncates_toward_zero_and_sign_doubles() {
    let semantic = dark_semantic();
    let n700 = hue_entry(&semantic, "neutral", 700);
    let n600 = hue_entry(&semantic, "neutral", 600);
    let n800 = hue_entry(&semantic, "neutral", 800);
    // V8a: decrease(x, 1.9) offset = trunc(-1.9) = -1 -> 600.
    assert_eq!(semantic.decrease(&n700, 1.9), n600);
    // V8b: decrease(x, -1.9) offset = trunc(1.9) = +1 -> 800 (double negation).
    assert_eq!(semantic.decrease(&n700, -1.9), n800);
    // V8c: decrease(x, 0.9) offset = trunc(-0.9) = 0 -> unchanged.
    assert_eq!(semantic.decrease(&n700, 0.9), n700);
    // V9: decrease(x, -1) moves UP one step.
    assert_eq!(semantic.decrease(&n700, -1.0), n800);
    // V1: decrease(x, 1) -> neutral.600 #1e1e1e with {neutral,600} provenance.
    let one = semantic.decrease(&n700, 1.0);
    assert_eq!(one.rgba, hex("#1e1e1e"));
    assert_eq!(
        one.provenance,
        Some(HueSource {
            hue: "neutral".to_owned(),
            step: 600
        })
    );
}

#[test]
fn f3_shift_nonfinite_amount_is_noop() {
    let semantic = dark_semantic();
    let n700 = hue_entry(&semantic, "neutral", 700);
    // V7: NaN / +Inf / -Inf -> offset 0, value AND provenance unchanged.
    for amount in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(semantic.decrease(&n700, amount), n700);
        assert_eq!(semantic.increase(&n700, amount), n700);
    }
}

#[test]
fn f3_shift_clamps_floor_ceiling_saturating_keeps_input_provenance() {
    let semantic = dark_semantic();
    let n100 = hue_entry(&semantic, "neutral", 100); // #ffffff
    let n700 = hue_entry(&semantic, "neutral", 700); // #141414
    let n900 = hue_entry(&semantic, "neutral", 900); // #030303
    // V5: clamp floor — result IS the input entry (provenance unchanged).
    let floor = semantic.decrease(&n100, 3.0);
    assert_eq!(floor, n100);
    assert_eq!(
        floor.provenance,
        Some(HueSource {
            hue: "neutral".to_owned(),
            step: 100
        })
    );
    // V6: clamp ceiling.
    let ceil = semantic.increase(&n900, 9.0);
    assert_eq!(ceil, n900);
    // V16: 1e30 must saturate (no wrap) to 900 / 100 respectively.
    assert_eq!(semantic.increase(&n700, 1e30).provenance.unwrap().step, 900);
    assert_eq!(semantic.decrease(&n700, 1e30).provenance.unwrap().step, 100);
}

#[test]
fn f3_shift_chains_with_provenance() {
    let semantic = dark_semantic();
    let n700 = hue_entry(&semantic, "neutral", 700);
    let n500 = hue_entry(&semantic, "neutral", 500); // #4c4c4c
    // V10/V11: decrease(decrease(x,1),1) == decrease(x,2) in value AND provenance.
    assert_eq!(semantic.decrease(&semantic.decrease(&n700, 1.0), 1.0), n500);
    assert_eq!(semantic.decrease(&n700, 2.0), n500);
}

// ── V3: default amount = 1 (types.ts amount defaults) ──────────────────────

#[test]
fn v3_default_amount_is_one() {
    let semantic = dark_semantic();
    let n700 = hue_entry(&semantic, "neutral", 700);
    assert_eq!(semantic.decrease_default(&n700), semantic.decrease(&n700, 1.0));
    assert_eq!(semantic.increase_default(&n700), semantic.increase(&n700, 1.0));
}

// ── F4: state precedence (resolve.ts statefulColor L168) ───────────────────
// Shipped dark background.action.primary: base=transparent,
// $hovered=$hue.neutral.700 (#141414), $focused=$hue.interactive.200 (#fab283),
// $selected=transparent, $disabled/$pressed absent -> fall back to base.

#[test]
fn f4_state_precedence_disabled_pressed_focused_selected_hovered() {
    let semantic = dark_semantic();
    let action = &semantic.background_action_primary;
    let transparent = [0, 0, 0, 0];
    // Base fallback when no state is active.
    assert_eq!(action.state(&state_on(&[])).rgba, transparent);
    // Single states.
    assert_eq!(action.state(&state_on(&["hovered"])).rgba, hex("#141414"));
    assert_eq!(action.state(&state_on(&["focused"])).rgba, hex("#fab283"));
    // Precedence pairs: first truthy in
    // [disabled, pressed, focused, selected, hovered] order wins.
    assert_eq!(
        action.state(&state_on(&["hovered", "focused"])).rgba,
        hex("#fab283"),
        "focused beats hovered"
    );
    assert_eq!(
        action.state(&state_on(&["hovered", "selected"])).rgba,
        transparent,
        "selected beats hovered even though selected resolves to transparent"
    );
    assert_eq!(
        action.state(&state_on(&["focused", "disabled"])).rgba,
        transparent,
        "disabled beats focused ($disabled absent -> base fallback slot)"
    );
    assert_eq!(
        action.state(&state_on(&["focused", "pressed"])).rgba,
        transparent,
        "pressed beats focused ($pressed absent -> base fallback slot)"
    );
}

// ── F5: frozen-Warning guard (ruling evidence) ─────────────────────────────
// Upstream authority: base.text.feedback.warning.base = "#f5a742" literal
// (dark); light.text.feedback.warning.base = $hue.accent.200 -> orange.200 =
// "#d68c27". Dark accent.200 (purple, #9d7cd8) feeds syntax keyword /
// markdown heading — it has NO warning authority.

#[test]
fn f5_dark_warning_matches_frozen_legacy_oracle_not_accent_purple() {
    let semantic = dark_semantic();
    assert_eq!(semantic.text_feedback_warning.rgba, hex("#f5a742"));
    assert_ne!(
        semantic.text_feedback_warning.rgba,
        hex("#9d7cd8"),
        "dark warning must NOT be modernized to dark accent.200 (purple)"
    );
}

#[test]
fn f5_light_warning_matches_frozen_legacy_oracle() {
    let asset: Value =
        serde_json::from_str(include_str!("../assets/opencode-v2.json"))
            .expect("shipped asset parses");
    let light = RuntimeTheme::from_asset("opencode-v2", &asset, ThemeMode::Light)
        .expect("light resolves");
    let semantic = light.semantic.expect("semantic present");
    assert_eq!(semantic.text_feedback_warning.rgba, hex("#d68c27"));
}

// ── F6: upstream state-key merge precedence (contextualActions) ────────────
// resolve.ts: surfaceVariant[key] ?? surfaceVariant.base ?? baseVariant[key]
// ?? baseVariant.base — a mode-level `base` beats a shared-`base` state key.
// Enabled/adapted from M02's commented f6: its synthetic minimal document
// cannot resolve (palette() requires the core roles), so the same precedence is
// pinned on the genuine shipped V2 document with a mode-level primary override.

#[test]
fn f6_state_key_merge_mode_base_beats_shared_base_state() {
    let mut doc: Value =
        serde_json::from_str(include_str!("../assets/opencode-v2.json"))
            .expect("shipped asset parses");
    let dark = doc["dark"].as_object_mut().expect("dark object");
    dark.insert(
        "background".to_owned(),
        serde_json::json!({ "action": { "primary": { "base": "#333333" } } }),
    );
    let theme = RuntimeTheme::from_asset("t", &doc, ThemeMode::Dark).expect("resolves");
    let action = &theme.semantic.expect("semantic present").background_action_primary;
    // Upstream: dark $hovered falls to dark base #333333, NOT shared
    // base $hovered ($hue.neutral.700).
    assert_eq!(action.state(&state_on(&["hovered"])).rgba, hex("#333333"));
    // Mode base also beats shared-base $focused ($hue.interactive.200).
    assert_eq!(action.state(&state_on(&["focused"])).rgba, hex("#333333"));
}

// ═══════════════════════════════════════════════════════════════════════════
// P21 — THEME-04/05/08/12/13/14/15
// Oracle: pinned upstream 450e7b92412c780a7b5a75226bb8d49aaca24e22.
// Every expected color is hardcoded below with the upstream key that owns it.
// ═══════════════════════════════════════════════════════════════════════════

fn dark_semantic_palette() -> SemanticPalette {
    RuntimeTheme::builtin_default(ThemeMode::Dark)
        .semantic
        .expect("shipped V2 asset resolves")
}

fn light_semantic_palette() -> SemanticPalette {
    RuntimeTheme::builtin_default(ThemeMode::Light)
        .semantic
        .expect("shipped V2 asset resolves")
}

// ── THEME-01 cross-check: bundled native JSON vs hardcoded upstream values ─
// Resolves `native_theme_assets/opencode.json` (`theme.<role>` references to
// `defs.*`) rather than the Rust constructor, so the JSON asset itself is
// verified for every slot in both modes.

#[test]
fn native_json_asset_resolves_every_slot_to_upstream_values() {
    let text = crate::native_theme_assets::lookup("opencode").expect("bundled opencode theme");
    let asset: Value = serde_json::from_str(text).expect("bundled JSON parses");
    let cases = [
        // (slot, theme role -> defs name, dark, light)
        (Slot::Background, "background -> darkStep1/lightStep1", "#0a0a0a", "#ffffff"),
        (Slot::BackgroundPanel, "backgroundPanel -> darkStep2/lightStep2", "#141414", "#fafafa"),
        (Slot::BackgroundElement, "backgroundElement -> darkStep3/lightStep3", "#1e1e1e", "#f5f5f5"),
        (Slot::Text, "text -> darkStep12/lightStep12", "#eeeeee", "#1a1a1a"),
        (Slot::TextMuted, "textMuted -> darkStep11/lightStep11", "#808080", "#8a8a8a"),
        (Slot::Primary, "primary -> darkStep9/lightStep9", "#fab283", "#3b7dd8"),
        (Slot::Border, "border -> darkStep7/lightStep7", "#484848", "#b8b8b8"),
        (Slot::Error, "error -> darkRed/lightRed", "#e06c75", "#d1383d"),
        (Slot::Warning, "warning -> darkOrange/lightOrange", "#f5a742", "#d68c27"),
        (Slot::Success, "success -> darkGreen/lightGreen", "#7fd88f", "#3d9a57"),
    ];
    for (slot, key, dark, light) in cases {
        let resolved_dark = palette_from_asset(&asset, ThemeMode::Dark).expect("dark");
        let resolved_light = palette_from_asset(&asset, ThemeMode::Light).expect("light");
        assert_eq!(resolved_dark.get(slot), hex(dark), "dark {key}");
        assert_eq!(resolved_light.get(slot), hex(light), "light {key}");
    }
}

// ── THEME-01 (V2): every native-JSON hue token, both modes, RGBA + provenance ─
// The shipped default theme `assets/opencode-v2.json` (`V2_DEFAULT_ASSET`) is
// the native default; the legacy `native_theme_assets/opencode.json` check
// above covers only the 10 core slots. This resolves EVERY published hue token
// of both mode blocks (direct hex hues and alias hues) and pins the resolved
// RGBA together with its {hue,step} provenance, so equal-valued adjacent
// swatches and alias identity stay distinguishable (the upstream resolver
// indexes swatch identity, not RGB; `packages/theme/src/tui/resolve.ts`).

#[test]
fn theme01_v2_native_json_resolves_every_hue_token_rgba_and_provenance() {
    let asset: Value = serde_json::from_str(include_str!("../assets/opencode-v2.json"))
        .expect("shipped V2 asset parses");
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let theme = RuntimeTheme::from_asset("opencode-v2", &asset, mode)
            .expect("shipped V2 asset resolves for both modes");
        let semantic = theme.semantic.expect("genuine V2 document attaches semantic");
        let hues = asset[mode.key()]["hue"].as_object().expect("mode hue map");
        assert!(!hues.is_empty(), "{mode}: hue map is empty");
        let mut checked = 0usize;
        for (name, value) in hues {
            let scale = semantic
                .scale(name)
                .unwrap_or_else(|| panic!("{mode}: hue {name} not published"));
            assert_eq!(scale.len(), 9, "{mode}: hue {name} must publish nine steps");
            if let Some(alias) = value.as_str() {
                // Alias hue (`$hue.<target>`): RGBA from the target scale, but
                // provenance keeps the ALIAS name (upstream resolves each alias
                // into its own scale of clones).
                let target = alias
                    .strip_prefix("$hue.")
                    .unwrap_or_else(|| panic!("{mode}: bad hue alias {alias}"));
                let target_scale = semantic.scale(target).expect("alias target published");
                for (index, step) in V2_STEPS.iter().enumerate() {
                    let color = &scale[index];
                    assert_eq!(
                        color.rgba, target_scale[index].rgba,
                        "{mode}: {name}.{step} alias rgba"
                    );
                    let expected = Some(HueSource { hue: name.clone(), step: *step });
                    assert_eq!(color.provenance, expected, "{mode}: {name}.{step} alias provenance");
                    checked += 1;
                }
            } else {
                let object = value
                    .as_object()
                    .unwrap_or_else(|| panic!("{mode}: hue {name} is not object/alias"));
                assert_eq!(object.len(), 9, "{mode}: hue {name} must contain nine steps");
                for step in V2_STEPS {
                    let token = object
                        .get(&step.to_string())
                        .and_then(Value::as_str)
                        .unwrap_or_else(|| panic!("{mode}: {name}.{step} missing"));
                    let expected = parse_color(token).expect("hue hex token");
                    let index = (step / 100 - 1) as usize;
                    let color = &scale[index];
                    assert_eq!(color.rgba, expected, "{mode}: {name}.{step} rgba");
                    assert_eq!(
                        color.provenance,
                        Some(HueSource { hue: name.clone(), step }),
                        "{mode}: {name}.{step} provenance"
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 0, "{mode}: no tokens checked");
    }
}

// ── THEME-04: step clamping / negative / fractional / nonfinite amounts ────

#[test]
fn theme04_shifted_step_matches_compile_hue_steps() {
    // `packages/theme/src/tui/resolve.ts` shift(): offset =
    // Number.isFinite(amount) ? Math.trunc(amount) : 0, then clamp the
    // position into [0, 8].
    let cases: [(u16, f64, u16, &str); 12] = [
        (700, 1.9, 800, "trunc(1.9) = +1 position"),
        (700, 1.999, 800, "still truncates to +1"),
        (700, 0.9, 700, "trunc(0.9) = 0"),
        (700, 0.0, 700, "zero offset"),
        (700, -0.9, 700, "trunc(-0.9) = 0"),
        (700, -1.0, 600, "negative amount moves down"),
        (700, -1.9, 600, "trunc(-1.9) = -1"),
        (100, -3.0, 100, "floor clamp"),
        (900, 3.0, 900, "ceiling clamp"),
        (700, f64::NAN, 700, "NaN is a no-op"),
        (700, f64::INFINITY, 700, "+Inf is a no-op"),
        (700, f64::NEG_INFINITY, 700, "-Inf is a no-op"),
    ];
    for (step, amount, expected, why) in cases {
        assert_eq!(shifted_step(step, amount), expected, "{why}");
    }
    // Saturation (no wrap) for absurd finite amounts, including the semantic
    // wrappers' sign handling.
    assert_eq!(shifted_step(700, 1e30), 900);
    assert_eq!(shifted_step(700, -1e30), 100);
    let semantic = dark_semantic_palette();
    let n700 = hue_entry(&semantic, "neutral", 700);
    assert_eq!(semantic.decrease(&n700, -1.9).provenance.unwrap().step, 800);
    assert_eq!(semantic.decrease(&n700, 0.9).provenance.unwrap().step, 700);
    assert_eq!(semantic.increase(&n700, f64::NAN).provenance.unwrap().step, 700);
    assert_eq!(semantic.increase(&n700, 1e30).provenance.unwrap().step, 900);
    assert_eq!(semantic.decrease(&n700, 1e30).provenance.unwrap().step, 100);
}

// ── THEME-05: exhaustive simultaneous-state precedence ───────────────────

#[test]
fn theme05_all_state_combinations_follow_disabled_pressed_focused_selected_hovered() {
    for (mode, semantic) in [
        (ThemeMode::Dark, dark_semantic_palette()),
        (ThemeMode::Light, light_semantic_palette()),
    ] {
        let action = &semantic.background_action_primary;
        // schema.ts ActionState = ["disabled","pressed","focused","selected","hovered"].
        let order = ["disabled", "pressed", "focused", "selected", "hovered"];
        for bits in 0u8..32 {
            let states: HashMap<String, bool> = order
                .iter()
                .enumerate()
                .map(|(index, name)| ((*name).to_owned(), bits & (1 << index) != 0))
                .collect();
            let expected = order
                .iter()
                .find(|name| states[**name])
                .copied()
                .unwrap_or("base");
            assert_eq!(action.active_state(&states), expected, "{mode} bits {bits:05b}");
            let expected_color = action.states.get(expected).unwrap_or(&action.base);
            assert_eq!(
                action.state(&states),
                expected_color,
                "{mode} bits {bits:05b}: color of {expected}"
            );
        }
    }
}

// ── THEME-08: syntax scopes, attributes, Markdown, extmarks, categorical ──

#[test]
fn theme08_syntax_table_matches_upstream_generate_syntax() {
    use crate::native_ui_style::{ATTR_BOLD, ATTR_ITALIC, ATTR_UNDERLINE};
    let dark = dark_semantic_palette();
    let rules = dark.syntax_rules();
    assert_eq!(rules.len(), SYNTAX_RULE_COUNT);
    // Declaration order + scopes from `packages/theme/src/tui/syntax.ts`.
    assert_eq!(rules[0].scope, &["default"]);
    assert_eq!(rules[1].scope, &["prompt"]);
    assert_eq!(rules[2].scope, &["extmark.file"]);
    assert_eq!(rules[3].scope, &["extmark.agent"]);
    assert_eq!(rules[4].scope, &["extmark.skill"]);
    assert_eq!(rules[5].scope, &["extmark.paste"]);
    assert_eq!(rules[6].scope, &["comment", "comment.documentation"]);
    assert_eq!(rules[35].scope, &["markup.underline"]);
    assert_eq!(rules[43].scope, &["diff.plus"]);
    assert_eq!(rules[48].scope, &["info"]);
    // Attributes.
    assert_eq!(rules[0].attributes, 0);
    assert_eq!(rules[2].attributes, ATTR_BOLD, "extmark.file bold");
    assert_eq!(rules[5].attributes, ATTR_BOLD, "extmark.paste bold");
    assert_eq!(rules[5].background.as_ref().map(|c| c.rgba), Some(hex("#f5a742")),
        "extmark.paste background = text.feedback.warning.base");
    assert_eq!(rules[6].attributes, ATTR_ITALIC, "comment italic");
    assert_eq!(rules[10].attributes, ATTR_BOLD | ATTR_ITALIC, "keyword.type bold italic");
    assert_eq!(rules[12].attributes, ATTR_ITALIC, "keyword italic");
    assert_eq!(rules[23].attributes, ATTR_BOLD, "markup.heading bold");
    assert_eq!(rules[24].attributes, ATTR_BOLD | ATTR_UNDERLINE, "markup.heading.1 bold underline");
    assert_eq!(rules[25].attributes, ATTR_BOLD, "markup.bold");
    assert_eq!(rules[26].attributes, ATTR_ITALIC, "markup.italic");
    assert_eq!(rules[31].attributes, ATTR_UNDERLINE, "markup.link underline");
    assert_eq!(rules[35].attributes, ATTR_UNDERLINE, "markup.underline");
    assert_eq!(rules[46].attributes, ATTR_BOLD, "error bold");
    // Token routes: prompt = accent.200; extmark.paste foreground =
    // text.action.primary.$focused (dark neutral.800, light neutral.900).
    assert_eq!(rules[1].foreground.rgba, hex("#9d7cd8"), "prompt = dark accent.200");
    assert_eq!(rules[5].foreground.rgba, hex("#0a0a0a"), "paste = dark primary.$focused");
    let light_rules = light_semantic_palette().syntax_rules();
    assert_eq!(light_rules[1].foreground.rgba, hex("#d68c27"), "prompt = light accent.200");
    assert_eq!(light_rules[5].foreground.rgba, hex("#ffffff"), "paste = light primary.$focused");
    // Backgrounds.
    assert_eq!(rules[30].background.as_ref().map(|c| c.rgba), Some(hex("#0a0a0a")),
        "markup.raw.inline background = background.base");
    assert_eq!(rules[43].background.as_ref().map(|c| c.rgba), Some(hex("#20303b")),
        "diff.plus background = diff.background.added");
    assert_eq!(rules[44].background.as_ref().map(|c| c.rgba), Some(hex("#37222c")),
        "diff.minus background = diff.background.removed");
    assert_eq!(rules[45].background.as_ref().map(|c| c.rgba), Some(hex("#141414")),
        "diff.delta background = diff.background.context");
}

#[test]
fn theme08_syntax_colors_match_upstream_tokens() {
    // dark: hue.{gray,red,orange,green,cyan,blue,purple} step 200 + literals.
    let dark = dark_semantic_palette();
    let dark_cases = [
        (dark.syntax.comment.rgba, "#808080", "syntax.comment = $hue.neutral.400"),
        (dark.syntax.keyword.rgba, "#9d7cd8", "syntax.keyword = $hue.accent.200 (purple.200)"),
        (dark.syntax.function.rgba, "#fab283", "syntax.function = $hue.interactive.200 (dark orange.200)"),
        (dark.syntax.variable.rgba, "#e06c75", "syntax.variable = $hue.red.200"),
        (dark.syntax.string.rgba, "#7fd88f", "syntax.string = $hue.green.200"),
        (dark.syntax.number.rgba, "#f5a742", "syntax.number literal"),
        (dark.syntax.type_name.rgba, "#e5c07b", "syntax.type literal"),
        (dark.syntax.operator.rgba, "#56b6c2", "syntax.operator = $hue.cyan.200"),
        (dark.syntax.punctuation.rgba, "#eeeeee", "syntax.punctuation = $hue.neutral.200"),
    ];
    for (actual, expected, key) in dark_cases {
        assert_eq!(actual, hex(expected), "dark {key}");
    }
    // light overrides number/type only; the rest inherit the shared base.
    let light = light_semantic_palette();
    let light_cases = [
        (light.syntax.comment.rgba, "#8a8a8a", "syntax.comment = $hue.neutral.400 (light)"),
        (light.syntax.keyword.rgba, "#d68c27", "syntax.keyword = $hue.accent.200 (orange.200)"),
        (light.syntax.function.rgba, "#3b7dd8", "syntax.function = $hue.interactive.200 (blue.200)"),
        (light.syntax.variable.rgba, "#d1383d", "syntax.variable = $hue.red.200"),
        (light.syntax.string.rgba, "#3d9a57", "syntax.string = $hue.green.200"),
        (light.syntax.number.rgba, "#d68c27", "syntax.number = $hue.accent.200 (light override)"),
        (light.syntax.type_name.rgba, "#b0851f", "syntax.type literal (light override)"),
        (light.syntax.operator.rgba, "#318795", "syntax.operator = $hue.cyan.200"),
        (light.syntax.punctuation.rgba, "#1a1a1a", "syntax.punctuation = $hue.neutral.200"),
    ];
    for (actual, expected, key) in light_cases {
        assert_eq!(actual, hex(expected), "light {key}");
    }
}

#[test]
fn theme08_markdown_roles_match_upstream_tokens() {
    let dark = dark_semantic_palette();
    for (actual, expected, key) in [
        (dark.markdown.text.rgba, "#eeeeee", "markdown.text"),
        (dark.markdown.heading.rgba, "#9d7cd8", "markdown.heading = accent.200"),
        (dark.markdown.link.rgba, "#fab283", "markdown.link = interactive.200 (dark orange.200)"),
        (dark.markdown.link_text.rgba, "#56b6c2", "markdown.linkText = cyan.200"),
        (dark.markdown.code.rgba, "#7fd88f", "markdown.code = green.200"),
        (dark.markdown.block_quote.rgba, "#e5c07b", "markdown.blockQuote"),
        (dark.markdown.emphasis.rgba, "#e5c07b", "markdown.emphasis"),
        (dark.markdown.strong.rgba, "#f5a742", "markdown.strong"),
        (dark.markdown.horizontal_rule.rgba, "#808080", "markdown.horizontalRule = neutral.400"),
        (dark.markdown.list_item.rgba, "#fab283", "markdown.listItem = interactive.200"),
        (dark.markdown.list_enumeration.rgba, "#56b6c2", "markdown.listEnumeration"),
        (dark.markdown.image.rgba, "#fab283", "markdown.image = interactive.200"),
        (dark.markdown.image_text.rgba, "#56b6c2", "markdown.imageText"),
        (dark.markdown.code_block.rgba, "#eeeeee", "markdown.codeBlock"),
    ] {
        assert_eq!(actual, hex(expected), "dark {key}");
    }
    let light = light_semantic_palette();
    for (actual, expected, key) in [
        (light.markdown.text.rgba, "#1a1a1a", "markdown.text"),
        (light.markdown.heading.rgba, "#d68c27", "markdown.heading = accent.200"),
        (light.markdown.link.rgba, "#3b7dd8", "markdown.link = interactive.200"),
        (light.markdown.link_text.rgba, "#318795", "markdown.linkText = cyan.200"),
        (light.markdown.code.rgba, "#3d9a57", "markdown.code = green.200"),
        (light.markdown.block_quote.rgba, "#b0851f", "markdown.blockQuote (light)"),
        (light.markdown.emphasis.rgba, "#b0851f", "markdown.emphasis (light)"),
        (light.markdown.strong.rgba, "#d68c27", "markdown.strong = accent.200"),
        (light.markdown.horizontal_rule.rgba, "#8a8a8a", "markdown.horizontalRule"),
        (light.markdown.list_item.rgba, "#3b7dd8", "markdown.listItem"),
        (light.markdown.list_enumeration.rgba, "#318795", "markdown.listEnumeration"),
        (light.markdown.image.rgba, "#3b7dd8", "markdown.image"),
        (light.markdown.image_text.rgba, "#318795", "markdown.imageText"),
        (light.markdown.code_block.rgba, "#1a1a1a", "markdown.codeBlock"),
    ] {
        assert_eq!(actual, hex(expected), "light {key}");
    }
}

/// F18: the pinned syntax table maps every `markup.list` marker — ordered and
/// unordered alike — onto `markdown.listItem` with no attribute
/// (`packages/theme/src/tui/syntax.ts:61`). `markdown.listEnumeration` is
/// resolved from the theme document but is not a marker consumer, so a marker
/// must never resolve to it.
#[test]
fn f18_markup_list_maps_to_markdown_list_item() {
    let dark = dark_semantic_palette();
    let rules = dark.syntax_rules();
    let list = rules
        .iter()
        .find(|rule| rule.scope.len() == 1 && rule.scope[0] == "markup.list")
        .expect("markup.list rule present");
    assert_eq!(list.attributes, 0, "list markers are color-only");
    assert_eq!(
        list.foreground.rgba, dark.markdown.list_item.rgba,
        "markup.list = markdown.listItem"
    );
    assert_ne!(
        list.foreground.rgba, dark.markdown.list_enumeration.rgba,
        "markup.list must not resolve to markdown.listEnumeration"
    );
    // Exactly one marker rule, so ordered markers cannot select a different
    // token through a second, invented `markdown.listEnumeration` consumer.
    assert_eq!(
        rules
            .iter()
            .filter(|rule| rule.scope.iter().any(|scope| *scope == "markup.list"))
            .count(),
        1
    );
    let light = light_semantic_palette();
    let light_list = light
        .syntax_rules()
        .into_iter()
        .find(|rule| rule.scope.len() == 1 && rule.scope[0] == "markup.list")
        .expect("markup.list rule present in light mode");
    assert_eq!(
        light_list.foreground.rgba, light.markdown.list_item.rgba,
        "light markup.list = markdown.listItem"
    );
}

#[test]
fn theme08_categorical_ordering_and_extmark_colors_match() {
    let dark = dark_semantic_palette();
    // base.categorical = ["blue","purple","green","orange","red"].
    assert_eq!(dark.categorical, ["blue", "purple", "green", "orange", "red"]);
    assert_eq!(dark.categorical_colors[0].rgba, hex("#5c9cf5"), "blue.200");
    assert_eq!(dark.categorical_colors[1].rgba, hex("#9d7cd8"), "purple.200");
    let light = light_semantic_palette();
    // light.categorical = ["purple","orange","green","blue","red"].
    assert_eq!(light.categorical, ["purple", "orange", "green", "blue", "red"]);
    assert_eq!(light.categorical_colors[0].rgba, hex("#7b5bb6"), "purple.200");
    assert_eq!(light.categorical_colors[1].rgba, hex("#d68c27"), "orange.200");
    // generateSyntax maps extmark.agent/skill to categorical[0]/[1].
    let dark_rules = dark.syntax_rules();
    assert_eq!(dark_rules[3].foreground.rgba, hex("#5c9cf5"));
    assert_eq!(dark_rules[4].foreground.rgba, hex("#9d7cd8"));
    let light_rules = light.syntax_rules();
    assert_eq!(light_rules[3].foreground.rgba, hex("#7b5bb6"));
    assert_eq!(light_rules[4].foreground.rgba, hex("#d68c27"));
}

#[test]
fn theme08_diff_tokens_stay_distinct_in_both_modes() {
    let dark = dark_semantic_palette().diff;
    for (actual, expected, key) in [
        (dark.added_text.rgba, "#4fd6be", "diff.text.added"),
        (dark.removed_text.rgba, "#c53b53", "diff.text.removed"),
        (dark.context_text.rgba, "#828bb8", "diff.text.context"),
        (dark.hunk_header_text.rgba, "#828bb8", "diff.text.hunkHeader"),
        (dark.added_background.rgba, "#20303b", "diff.background.added"),
        (dark.removed_background.rgba, "#37222c", "diff.background.removed"),
        (dark.context_background.rgba, "#141414", "diff.background.context = neutral.700"),
        (dark.added_highlight.rgba, "#b8db87", "diff.highlight.added"),
        (dark.removed_highlight.rgba, "#e26a75", "diff.highlight.removed"),
        (dark.line_number_text.rgba, "#8f8f8f", "diff.lineNumber.text"),
        (dark.added_line_number_background.rgba, "#1b2b34", "diff.lineNumber.background.added"),
        (dark.removed_line_number_background.rgba, "#2d1f26", "diff.lineNumber.background.removed"),
    ] {
        assert_eq!(actual, hex(expected), "dark {key}");
    }
    assert_ne!(dark.added_text.rgba, dark.added_background.rgba);
    assert_ne!(dark.added_background.rgba, dark.added_line_number_background.rgba);
    // diff.text.hunkHeader aliases diff.text.context (both #828bb8) but must not
    // collapse onto the added/removed line colors.
    assert_eq!(dark.context_text.rgba, dark.hunk_header_text.rgba);
    assert_ne!(dark.context_text.rgba, dark.added_text.rgba);
    assert_ne!(dark.context_text.rgba, dark.removed_text.rgba);
    let light = light_semantic_palette().diff;
    for (actual, expected, key) in [
        (light.added_text.rgba, "#1e725c", "diff.text.added"),
        (light.removed_text.rgba, "#c53b53", "diff.text.removed (shared base)"),
        (light.context_text.rgba, "#7086b5", "diff.text.context"),
        (light.added_background.rgba, "#d5e5d5", "diff.background.added"),
        (light.removed_background.rgba, "#f7d8db", "diff.background.removed"),
        (light.context_background.rgba, "#fafafa", "diff.background.context = neutral.700"),
        (light.added_highlight.rgba, "#4db380", "diff.highlight.added"),
        (light.removed_highlight.rgba, "#f52a65", "diff.highlight.removed"),
        (light.line_number_text.rgba, "#595959", "diff.lineNumber.text"),
        (light.added_line_number_background.rgba, "#c5d5c5", "diff.lineNumber.background.added"),
        (light.removed_line_number_background.rgba, "#e7c8cb", "diff.lineNumber.background.removed"),
    ] {
        assert_eq!(actual, hex(expected), "light {key}");
    }
}

// ── THEME-12: picker preview/cancel + locked/system mode preferences ─────

#[test]
fn theme12_picker_preview_cancel_and_confirm_preserve_preferences() {
    let mut controller = ThemeController::new(
        ThemePreferences { name: "opencode".to_owned(), mode: ModePreference::System },
        None,
        ThemeMode::Dark,
    );
    controller.preview("nord");
    assert_eq!(controller.active_name(), "nord", "movement previews immediately");
    // THEME-12: upstream `dialog-theme-list.tsx:32-37` `onMove` -> `themes.set`
    // -> `context/theme.tsx:341-349` persists the selection immediately.
    assert_eq!(
        controller.persisted().name,
        "nord",
        "movement previews AND persists immediately"
    );
    assert_eq!(controller.cancel_pick().name, "opencode", "cancel restores AND persists initial");
    assert_eq!(controller.active_name(), "opencode");

    controller.preview("nord");
    controller.preview("dracula");
    let confirmed = controller.confirm_pick();
    assert_eq!(confirmed.name, "dracula");
    assert_eq!(controller.active_name(), "dracula");
    assert_eq!(controller.persisted(), &confirmed);
}

#[test]
fn theme12_live_picker_previews_on_move_and_reverts_on_cancel() {
    // THEME-12 live consumer: the exact sequence `tui_entry.rs` performs.
    let mut picker = ThemePicker::open(
        ThemePreferences {
            name: "opencode".to_owned(),
            mode: ModePreference::System,
        },
        None,
        ThemeMode::Dark,
    );
    assert_eq!(picker.on_move("nord"), "nord");
    assert_eq!(picker.on_move("dracula"), "dracula");
    assert_eq!(
        picker.on_cancel(),
        "opencode",
        "Esc restores the pre-open selection"
    );
    assert_eq!(picker.active_name(), "opencode");
    // A fresh picker confirms the previewed name.
    let mut picker = ThemePicker::open(
        ThemePreferences {
            name: "opencode".to_owned(),
            mode: ModePreference::System,
        },
        None,
        ThemeMode::Dark,
    );
    picker.on_move("nord");
    assert_eq!(picker.on_confirm(), "nord");
    assert_eq!(picker.active_name(), "nord");
}

#[test]
fn theme12_locked_mode_ignores_renderer_and_system_changes_keep_lock() {
    let mut controller = ThemeController::new(
        ThemePreferences {
            name: "opencode".to_owned(),
            mode: ModePreference::Locked(ThemeMode::Light),
        },
        Some(ThemeMode::Dark),
        ThemeMode::Dark,
    );
    assert_eq!(controller.mode(), ThemeMode::Light, "lock beats renderer/startup");
    assert!(controller.mode_locked());
    assert!(!controller.on_renderer_mode(ThemeMode::Dark), "locked ignores THEME_MODE");
    assert_eq!(controller.mode(), ThemeMode::Light);

    // `theme.mode: "system"` frees the lock and adopts the renderer mode.
    assert!(controller.on_declared_mode("system", Some(ThemeMode::Dark)));
    assert!(!controller.mode_locked());
    assert_eq!(controller.mode(), ThemeMode::Dark);
    assert_eq!(controller.persisted().mode, ModePreference::System);
    // Now renderer events apply (without persisting).
    assert!(controller.on_renderer_mode(ThemeMode::Light));
    assert_eq!(controller.mode(), ThemeMode::Light);
    assert_eq!(controller.persisted().mode, ModePreference::System);
    // Declaring a mode pins it again.
    assert!(controller.on_declared_mode("light", Some(ThemeMode::Dark)));
    assert!(controller.mode_locked());
    assert!(!controller.on_declared_mode("sepia", None), "unknown declarations change nothing");
}

#[test]
fn theme12_one_mode_theme_preserves_requested_mode_preference() {
    let mut doc: Value = serde_json::from_str(include_str!("../assets/opencode-v2.json"))
        .expect("shipped asset parses");
    doc.as_object_mut().expect("object").remove("light");
    let theme = RuntimeTheme::from_asset("dark-only", &doc, ThemeMode::Light).expect("resolves");
    assert_eq!(theme.mode, ThemeMode::Dark, "renders the only published mode");
    assert_eq!(theme.requested_mode, ThemeMode::Light, "preference preserved");
    // A later dual-mode selection reuses the preference.
    assert_eq!(
        select_theme_mode(&[ThemeMode::Light, ThemeMode::Dark], theme.requested_mode),
        ThemeMode::Light
    );
    // setMode refuses unpublished modes.
    let mut controller = ThemeController::new(
        ThemePreferences { name: "dark-only".to_owned(), mode: ModePreference::System },
        None,
        ThemeMode::Dark,
    );
    assert!(controller
        .set_mode_if_supported(ThemeMode::Light, &[ThemeMode::Dark])
        .is_none());
    assert!(controller
        .set_mode_if_supported(ThemeMode::Dark, &[ThemeMode::Dark])
        .is_some());
}

// ── THEME-13: cold start / cache / palette reply, alpha 0 stays 0 ────────

fn terminal_white_on_black() -> TerminalPalette {
    TerminalPalette::new(
        Some(hex("#ffffff")),
        Some(hex("#0a0a0a")),
        vec![hex("#000000"), hex("#800000"), hex("#008000"), hex("#808000")],
    )
}

#[test]
fn theme13_cold_start_never_blocks_and_uses_cache_or_fallback() {
    // Empty cache: first paint uses the opencode fallback and starts no probe.
    let mut cold = SystemThemeState::cold_start(None, None, ThemeMode::Dark);
    assert!(cold.uses_fallback());
    assert_eq!(cold.request_probe(), ProbeOutcome::Idle, "no palette query before paint");
    assert_eq!(cold.mode(), ThemeMode::Dark);
    // Usable cache: system palette available immediately, mode inferred.
    let cached = SystemThemeState::cold_start(
        Some(terminal_white_on_black()),
        None,
        ThemeMode::Light,
    );
    assert!(!cached.uses_fallback());
    assert_eq!(cached.mode(), ThemeMode::Dark, "dark terminal bg wins over startup light");
    // Unusable cache is ignored (needs fg/bg sources).
    let unusable = TerminalPalette::new(None, None, vec![hex("#000000")]);
    assert!(!unusable.usable());
    assert!(SystemThemeState::cold_start(Some(unusable), None, ThemeMode::Dark).uses_fallback());
}

#[test]
fn theme13_probe_is_sixteen_colors_serial_and_queues_one_followup() {
    assert_eq!(TERMINAL_PALETTE_SIZE, 16);
    let mut state = SystemThemeState::cold_start(None, None, ThemeMode::Dark);
    assert_eq!(state.after_paint(), ProbeOutcome::Started);
    assert_eq!(state.request_probe(), ProbeOutcome::Idle, "no concurrent probe");
    let reply = state.palette_reply(terminal_white_on_black());
    assert_eq!(reply, ProbeOutcome::Started, "queued refresh runs after reply");
    assert_eq!(state.palette_reply(terminal_white_on_black()), ProbeOutcome::Usable);
    assert_eq!(state.probe_failed(), ProbeOutcome::Idle);
    // Unusable replies are ignored (no palette swap).
    let mut state = SystemThemeState::cold_start(None, None, ThemeMode::Dark);
    state.after_paint();
    let unusable = TerminalPalette::new(None, None, vec![hex("#ffffff")]);
    assert_eq!(state.palette_reply(unusable), ProbeOutcome::Idle);
    assert!(state.uses_fallback());
    // Recognised terminal notifications queue a refresh; others do not.
    let mut state = SystemThemeState::cold_start(Some(terminal_white_on_black()), None, ThemeMode::Dark);
    assert!(!state.on_theme_notification("\x1b[?25h"));
    assert!(state.on_theme_notification("\x1b[?997;1n"));
    assert_eq!(state.after_paint(), ProbeOutcome::Started);
}

#[test]
fn theme13_system_palette_keeps_zero_alpha_and_infers_from_default_bg_only() {
    let palette = terminal_white_on_black()
        .system_palette(ThemeMode::Dark)
        .expect("usable palette");
    let background = palette.get(Slot::Background);
    assert_eq!(&background[..3], &[0x0a, 0x0a, 0x0a], "terminal bg RGB retained");
    assert_eq!(background[3], 0, "system background alpha stays 0 (transparency)");
    assert_eq!(palette.get(Slot::Text), hex("#ffffff"), "default foreground preferred");
    assert_eq!(palette.get(Slot::Primary), ansi_to_rgba(6), "primary = cyan");
    assert_eq!(palette.get(Slot::Error), ansi_to_rgba(1), "error = red");
    assert_eq!(palette.get(Slot::Warning), ansi_to_rgba(3), "warning = yellow");
    assert_eq!(palette.get(Slot::Success), ansi_to_rgba(2), "success = green");
    assert_ne!(palette.get(Slot::BackgroundPanel), palette.get(Slot::BackgroundElement));

    // Mode inference uses the actual default background; palette slot 0 is
    // only a data fallback and never decides the mode.
    let bright_slot0 = TerminalPalette::new(
        Some(hex("#111111")),
        Some(hex("#000000")),
        vec![hex("#ffffff")],
    );
    assert_eq!(bright_slot0.mode(), Some(ThemeMode::Dark));
    let dark_slot0 = TerminalPalette::new(
        Some(hex("#eeeeee")),
        Some(hex("#ffffff")),
        vec![hex("#000000")],
    );
    assert_eq!(dark_slot0.mode(), Some(ThemeMode::Light));
    // No default background: no inference at all.
    let no_default = TerminalPalette::new(Some(hex("#eeeeee")), None, vec![hex("#ffffff")]);
    assert_eq!(no_default.mode(), None);

    // A locked mode is never overridden by palette inference.
    let mut locked = SystemThemeState::cold_start(None, Some(ThemeMode::Light), ThemeMode::Dark);
    locked.after_paint();
    locked.palette_reply(terminal_white_on_black());
    assert_eq!(locked.mode(), ThemeMode::Light);

    // Alpha 0 survives the palette boundary unmodified.
    assert_eq!(Palette::from_rgba_table([[1, 2, 3, 0]; ROLE_COUNT]).get(Slot::Background)[3], 0);
}

// ── THEME-14: syntax replacement cannot free before renderer idle ────────

#[test]
fn theme14_syntax_replacement_is_retained_until_renderer_idle() {
    use std::rc::Rc;
    let handle = Rc::new("syntax-style");
    let mut arena = SyntaxStyleArena::new();
    arena.install(Rc::clone(&handle));
    assert_eq!(arena.retained_count(), 0);
    arena.begin_frame();
    // Streaming replacement while a frame is in flight.
    arena.install(Rc::clone(&handle));
    assert_eq!(arena.retained_count(), 1, "previous style retained, not freed");
    assert_eq!(Rc::strong_count(&handle), 3, "external + current + retained");
    assert_eq!(arena.release_idle(), 0, "idle release refused during a frame");
    assert_eq!(Rc::strong_count(&handle), 3);
    arena.begin_frame();
    assert_eq!(arena.end_frame(), 0, "another frame still in flight");
    assert_eq!(arena.end_frame(), 1, "last frame idle releases the retained style");
    assert_eq!(Rc::strong_count(&handle), 2, "only current + external remain");
    arena.end_frame();
    assert_eq!(arena.release_idle(), 0, "nothing left to release");
    arena.shutdown();
    assert_eq!(Rc::strong_count(&handle), 1);
}

#[test]
fn theme14_live_streaming_replacement_retains_style_until_frame_end() {
    use std::rc::Rc;
    let style_a = Rc::new("style-a");
    let style_b = Rc::new("style-b");
    let mut arena = SyntaxStyleArena::new();
    arena.install(Rc::clone(&style_a));
    arena.begin_frame();
    arena.install(Rc::clone(&style_b));
    assert_eq!(arena.retained_count(), 1, "A remains live during the frame");
    assert_eq!(Rc::strong_count(&style_a), 2, "external + retained A");
    assert_eq!(arena.end_frame(), 1, "the last frame releases exactly A");
    assert_eq!(arena.retained_count(), 0);
    assert_eq!(Rc::strong_count(&style_a), 1, "only the external A reference remains");
    assert_eq!(arena.current(), Some(&style_b));
}

// ── THEME-15: cursor shape/blink/default/disabled/focus ──────────────────

#[test]
fn theme15_cursor_config_defaults_and_shape_parsing() {
    // Absent cursor object: OpenTUI receives undefined (terminal setting).
    assert_eq!(CursorConfig::from_json(&Value::Null), Ok(None));
    // Present but empty: block + blinking true.
    assert_eq!(
        CursorConfig::from_json(&json!({})),
        Ok(Some(CursorConfig::new(CursorShape::Block, true)))
    );
    assert_eq!(
        CursorConfig::from_json(&json!({"style":"underline","blinking":false})),
        Ok(Some(CursorConfig::new(CursorShape::Underline, false)))
    );
    for (name, shape) in [
        ("block", CursorShape::Block),
        ("underline", CursorShape::Underline),
        ("line", CursorShape::Line),
        ("default", CursorShape::Default),
    ] {
        assert_eq!(CursorShape::parse(name), Some(shape));
        assert_eq!(shape.as_str(), name);
    }
    assert_eq!(
        CursorConfig::from_json(&json!({"style":"beam"})),
        Err(CursorConfigError::UnknownStyle)
    );
    assert_eq!(
        CursorConfig::from_json(&json!({"style":4})),
        Err(CursorConfigError::StyleNotString)
    );
    assert_eq!(
        CursorConfig::from_json(&json!({"blinking":"yes"})),
        Err(CursorConfigError::BlinkingNotBool)
    );
    assert_eq!(
        CursorConfig::from_json(&json!("block")),
        Err(CursorConfigError::NotAnObject)
    );
}

#[test]
fn theme15_cursor_color_is_theme_token_independent_of_prompt_background() {
    let semantic = dark_semantic_palette();
    let config = CursorConfig::new(CursorShape::Block, true);
    // Enabled: composer cursorColor = theme.text.base.
    let enabled = resolve_cursor(Some(config), &semantic, CursorState { focused: true, disabled: false });
    assert_eq!(enabled.color, semantic.text_base.rgba);
    assert_eq!(enabled.color, hex("#eeeeee"), "text.base = $hue.neutral.200");
    assert!(enabled.visible);
    // Disabled: background.raised.base, NOT the prompt surface.
    let disabled = resolve_cursor(Some(config), &semantic, CursorState { focused: true, disabled: true });
    assert_eq!(disabled.color, hex("#141414"), "background.raised.base = neutral.700");
    assert_ne!(disabled.color, semantic.background_base.rgba);
    // The color is the token itself even when the prompt background differs.
    let mut shifted = semantic.clone();
    shifted.background_base = HueColor::literal(hex("#123456"));
    let still = resolve_cursor(Some(config), &shifted, CursorState { focused: true, disabled: false });
    assert_eq!(still.color, enabled.color);
    // Focus governs visibility; shape/blink survive an unfocused frame.
    let unfocused = resolve_cursor(
        Some(CursorConfig::new(CursorShape::Line, false)),
        &semantic,
        CursorState { focused: false, disabled: false },
    );
    assert!(!unfocused.visible);
    assert_eq!(unfocused.shape, CursorShape::Line);
    assert!(!unfocused.blinking);
    // Absent config: default shape, no blink override.
    let default = resolve_cursor(None, &semantic, CursorState { focused: true, disabled: false });
    assert_eq!(default.shape, CursorShape::Default);
    assert!(!default.blinking);
}

#[test]
fn theme15_present_default_style_forwards_id_three_distinct_from_absent() {
    // Upstream `config/index.tsx:60-67`: `default` is a real member of the
    // style literal set; only an ABSENT `tui.cursor` object leaves the
    // `input.cursorStyle` assignment untouched (`prompt/index.tsx:356`). A
    // present `{style: "default"}` therefore forwards the OpenTUI `3`
    // "default" id (preserve the terminal setting) rather than the `255`
    // no-change sentinel -- the two are NOT interchangeable.
    let semantic = dark_semantic_palette();
    let state = CursorState { focused: true, disabled: false };
    let (style, blinking, color) = cursor_wire(
        Some(CursorConfig::new(CursorShape::Default, true)),
        &semantic,
        state,
    );
    assert_eq!(style, Some(3), "present default forwards the ABI default id");
    assert_eq!(blinking, Some(true), "blinking still carried beside default");
    assert_eq!(color, semantic.text_base.rgba);
    let (absent, blink_absent, _) = cursor_wire(None, &semantic, state);
    assert_eq!(absent, None);
    assert_ne!(absent, style, "absent (None) must differ from present default (Some(3))");
    assert_eq!(blink_absent, None);
}

#[test]
fn theme14_cursor_wire_matches_abi_ids_and_leaves_shape_unchanged_when_absent() {
    // OpenTUI `CursorStyle` ids (`zig.ts:280`): block 0, line 1, underline 2,
    // default 3.
    for (shape, id) in [
        (CursorShape::Block, 0u8),
        (CursorShape::Line, 1),
        (CursorShape::Underline, 2),
        (CursorShape::Default, 3),
    ] {
        assert_eq!(shape.wire_style(), id);
    }
    let semantic = dark_semantic_palette();
    let state = CursorState { focused: true, disabled: false };
    // Present config: forward the resolved id and blink, colour text.base.
    let (style, blinking, color) = cursor_wire(
        Some(CursorConfig::new(CursorShape::Underline, false)),
        &semantic,
        state,
    );
    assert_eq!(style, Some(2));
    assert_eq!(blinking, Some(false));
    assert_eq!(color, semantic.text_base.rgba);
    // Absent config: style/blink are `None` (ABI sentinel 255 -> terminal keeps
    // its own cursor); colour still forwards text.base.
    let (style, blinking, color) = cursor_wire(None, &semantic, state);
    assert_eq!(style, None);
    assert_eq!(blinking, None);
    assert_eq!(color, semantic.text_base.rgba);
    // Disabled: colour is background.raised.base, still forwarded.
    let (_, _, color) = cursor_wire(
        Some(CursorConfig::new(CursorShape::Block, true)),
        &semantic,
        CursorState { focused: true, disabled: true },
    );
    assert_eq!(color, hex("#141414"));
}

// ── UIKIT-V2-THEME-RESOLVER: mode-selected document + boundary coverage ──
// The immutable owner probe (theme-v2-probe.py) resolves an already-selected
// V2 document through the runtime palette boundary. Upstream `selectThemeMode`
// merges base into the requested mode and drops the mode/`base` keys, leaving
// the semantic sections at the root; the base code keyed V2 detection on the
// shared `base` key alone and fell through to the legacy `theme` table, failing
// with `NotAnObject { context: "theme" }`. These tests pin the corrected path.

fn selected_v2_document(mode: ThemeMode) -> Value {
    // Read the same bytes the production loader reads (V2_DEFAULT_ASSET),
    // not a parallel copy that could drift silently.
    let asset: Value = serde_json::from_str(V2_DEFAULT_ASSET)
        .expect("shipped asset parses");
    let root = asset.as_object().expect("shipped asset is an object");
    let (_, merged) = v2_select_and_merge(root, mode).expect("merge succeeds");
    assert!(!merged.as_object().unwrap().contains_key("base"));
    merged
}

#[test]
fn v2_selected_document_resolves_through_both_boundaries_in_both_modes() {
    for (mode, background, primary, dialog_background) in [
        (ThemeMode::Dark, "#0a0a0a", "#fab283", "#141414"),
        (ThemeMode::Light, "#ffffff", "#3b7dd8", "#fafafa"),
    ] {
        let selected = selected_v2_document(mode);
        let core = palette_from_asset(&selected, mode).expect("core palette resolves");
        assert_eq!(core.get(Slot::Background), hex(background), "{mode} background");
        assert_eq!(core.get(Slot::Primary), hex(primary), "{mode} primary");

        let theme = RuntimeTheme::from_asset("selected-v2", &selected, mode)
            .expect("typed theme resolves");
        assert!(theme.semantic.is_some(), "{mode} semantic projection present");
        assert_eq!(theme.mode, mode);
        assert_eq!(theme.palette.get(Slot::Background), hex(background));
        assert_eq!(theme.dialog.get(Slot::Background), hex(dialog_background));
        assert_ne!(theme.dialog.get(Slot::Background), theme.palette.get(Slot::Background));
    }
}

#[test]
fn v2_hand_built_selected_document_resolves_through_public_boundaries() {
    // The immutable owner probe builds an ALREADY-SELECTED V2 document by hand
    // (upstream `selectThemeMode` merges base into the requested mode and drops
    // the mode/`base` keys, leaving the semantic sections at the root) and
    // resolves it through the public palette boundary. The base code keyed V2
    // detection on the shared `base` key alone, so this document fell through
    // to the legacy `theme` table with `NotAnObject { context: "theme" }`.
    // Pin that exact scenario using only public APIs and a minimal document,
    // so a future regression in `is_v2_document` cannot silently reintroduce
    // the misroute even if the shipped-asset tests keep passing.
    let document = json!({
        "$schema": "https://opencode.ai/theme.json",
        "hue": {
            "gray": {
                "100": "#ffffff", "200": "#eeeeee", "300": "#b5b5b5",
                "400": "#808080", "500": "#4c4c4c", "600": "#1e1e1e",
                "700": "#141414", "800": "#0a0a0a", "900": "#030303"
            },
            "neutral": "$hue.gray"
        },
        "background": {
            "base": "$hue.neutral.800",
            "raised": { "base": "$hue.neutral.700", "high": "$hue.neutral.600" },
            "action": { "primary": { "base": "transparent", "$focused": "$hue.neutral.200" } }
        },
        "text": {
            "base": "$hue.neutral.200",
            "muted": "$hue.neutral.400",
            "feedback": {
                "error": { "base": "#e06c75" },
                "warning": { "base": "#f5a742" },
                "success": { "base": "#7fd88f" }
            }
        },
        "border": { "base": "#484848" }
    });
    assert!(!document.as_object().unwrap().contains_key("base"));
    assert!(!document.as_object().unwrap().contains_key("theme"));

    let palette = palette_from_asset(&document, ThemeMode::Dark)
        .expect("selected document resolves through the core palette boundary");
    assert_eq!(palette.get(Slot::Background), hex("#0a0a0a"));
    assert_eq!(palette.get(Slot::BackgroundPanel), hex("#141414"));
    assert_eq!(palette.get(Slot::BackgroundElement), hex("#1e1e1e"));
    assert_eq!(palette.get(Slot::Primary), hex("#eeeeee"));
    assert_eq!(palette.get(Slot::Error), hex("#e06c75"));

    let theme = RuntimeTheme::from_asset("selected", &document, ThemeMode::Dark)
        .expect("selected document resolves through the typed runtime boundary");
    assert_eq!(theme.mode, ThemeMode::Dark);
    assert_eq!(theme.palette.get(Slot::Background), hex("#0a0a0a"));
    assert_eq!(theme.dialog.get(Slot::Background), hex("#0a0a0a"));
    // No semantic sections are published, so the typed view degrades to the
    // core palette without failing the document.
    assert!(theme.semantic.is_none());
}

#[test]
fn v2_detection_keeps_legacy_assets_on_the_legacy_path() {
    let text = crate::native_theme_assets::lookup("opencode").expect("legacy asset");
    let value: Value = serde_json::from_str(text).expect("legacy JSON parses");
    assert!(!is_v2_document(value.as_object().unwrap()));
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        assert!(palette_from_asset(&value, mode).is_ok(), "legacy {mode} palette resolves");
        let theme = RuntimeTheme::from_asset("opencode", &value, mode).expect("legacy theme loads");
        assert!(theme.semantic.is_some(), "legacy semantic roles migrate in {mode}");
    }
}

#[test]
fn v2_one_mode_document_falls_back_and_preserves_requested_preference() {
    // Upstream `selectThemeMode` (`select.ts:8-24`): a document that publishes
    // only one mode renders that mode while the caller's requested preference
    // is preserved for a later dual-mode selection. The available mode is
    // chosen from `[light, dark]` order, never guessed from the request
    // (audit T07/T12).
    let mut doc: Value = serde_json::from_str(V2_DEFAULT_ASSET)
        .expect("shipped asset parses");
    doc.as_object_mut()
        .expect("shipped asset is an object")
        .remove("light"); // leave only the dark mode block
    assert!(!doc.as_object().unwrap().contains_key("light"));

    let theme = RuntimeTheme::from_asset("one-mode", &doc, ThemeMode::Light)
        .expect("one-mode document resolves");
    assert_eq!(theme.mode, ThemeMode::Dark, "renders the only published mode");
    assert_eq!(theme.requested_mode, ThemeMode::Light, "preference preserved");
    assert_eq!(theme.palette.get(Slot::Background), hex("#0a0a0a"));
    assert_eq!(theme.palette.get(Slot::Primary), hex("#fab283"));
    assert!(theme.semantic.is_some(), "dark semantic projection resolves fully");
}

#[test]
fn v2_invalid_references_steps_and_shapes_fail_closed() {
    let shipped: Value = serde_json::from_str(V2_DEFAULT_ASSET)
        .expect("shipped asset parses");

    // Every hue step outside 100..900 or non-numeric fails closed; no heuristic
    // snapping onto a nearby published step.
    for token in ["$hue.neutral.0", "$hue.neutral.foo", "$hue.neutral.1000"] {
        let mut doc = shipped.clone();
        doc["base"]["background"]["base"] = Value::String(token.into());
        assert!(palette_from_asset(&doc, ThemeMode::Dark).is_err(), "{token} fails closed");
    }
    // Missing targets fail closed.
    let mut missing = shipped.clone();
    missing["base"]["background"]["base"] = Value::String("$background.nonexistent".into());
    assert!(palette_from_asset(&missing, ThemeMode::Dark).is_err());

    // A cyclic semantic reference fails the typed boundary but not the ten-slot
    // core boundary (which never reads the syntax projection).
    let mut cyclic = shipped.clone();
    cyclic["base"]["syntax"]["keyword"] = Value::String("$syntax.function".into());
    cyclic["base"]["syntax"]["function"] = Value::String("$syntax.keyword".into());
    assert!(palette_from_asset(&cyclic, ThemeMode::Dark).is_ok());
    assert!(RuntimeTheme::from_asset("cyclic", &cyclic, ThemeMode::Dark).is_err());

    // No published mode and a non-object document both fail closed.
    assert!(palette_from_asset(&json!({ "base": { "hue": {} } }), ThemeMode::Dark).is_err());
    assert!(palette_from_asset(&json!("bad"), ThemeMode::Dark).is_err());
}

#[test]
fn v2_structural_expansion_and_contextual_references_resolve() {
    let mut doc: Value = serde_json::from_str(V2_DEFAULT_ASSET)
        .expect("shipped asset parses");
    // Repoint a core slot at an expanded formfield state, and the dialog border
    // at an expanded feedback-muted variant, so the fill-only expansion is
    // observable through resolved RGBA. The per-mode `border` layer overrides
    // `base.border` (the light document pins `#b8b8b8`), so it has to be
    // repointed too or the reference below is never consulted in light mode.
    for layer in ["base", "light", "dark"] {
        doc[layer]["border"] = json!({ "base": "$background.formfield.$hovered" });
    }
    doc["base"]["@dialog"]["border"] = json!({ "base": "$text.feedback.error.muted" });
    for (mode, formfield_base, error) in [
        (ThemeMode::Dark, "#0a0a0a", "#e06c75"),
        (ThemeMode::Light, "#ffffff", "#d1383d"),
    ] {
        let theme = RuntimeTheme::from_asset("expansion", &doc, mode).expect("resolves");
        assert_eq!(theme.palette.get(Slot::Border), hex(formfield_base), "{mode} formfield state");
        assert_eq!(theme.dialog.get(Slot::Border), hex(error), "{mode} feedback muted in dialog");
    }
}

#[test]
fn v2_dialog_action_state_precedence_surface_beats_base() {
    let shipped: Value = serde_json::from_str(V2_DEFAULT_ASSET)
        .expect("shipped asset parses");

    // surface explicit state beats the base document's explicit state.
    let mut doc = shipped.clone();
    doc["base"]["@dialog"]["background"]["action"] =
        json!({ "primary": { "$focused": "#123456" } });
    let theme = RuntimeTheme::from_asset("dialog", &doc, ThemeMode::Dark).expect("resolves");
    assert_eq!(theme.dialog.get(Slot::Primary), hex("#123456"));
    assert_eq!(theme.palette.get(Slot::Primary), hex("#fab283"), "root palette unchanged");

    // surface.base beats the base document's explicit state.
    let mut base_only = doc.clone();
    base_only["base"]["@dialog"]["background"]["action"] =
        json!({ "primary": { "base": "#234567" } });
    let theme = RuntimeTheme::from_asset("dialog", &base_only, ThemeMode::Dark).expect("resolves");
    assert_eq!(theme.dialog.get(Slot::Primary), hex("#234567"));
}

#[test]
fn v2_core_only_document_resolves_without_semantic_projection() {
    let doc = json!({
        "base": {
            "background": {
                "base": "#0a0a0a",
                "raised": { "base": "#141414", "high": "#1e1e1e" },
                "action": { "primary": { "base": "#333333", "$focused": "#444444" } }
            },
            "text": {
                "base": "#eeeeee",
                "muted": "#808080",
                "feedback": {
                    "error": { "base": "#e06c75" },
                    "warning": { "base": "#f5a742" },
                    "success": { "base": "#7fd88f" }
                }
            },
            "border": { "base": "#484848" },
            "@dialog": { "background": { "base": "$background.raised.high" } }
        },
        "dark": { "hue": {} }
    });
    let theme = RuntimeTheme::from_asset("core-only", &doc, ThemeMode::Dark)
        .expect("core-only document resolves");
    assert!(theme.semantic.is_none(), "no semantic section is published");
    assert_eq!(theme.palette.get(Slot::Background), hex("#0a0a0a"));
    assert_eq!(theme.dialog.get(Slot::Background), hex("#1e1e1e"));
}

#[test]
fn v2_document_depth_bound_fails_closed() {
    let mut nested = json!({});
    for _ in 0..(V2_MAX_JSON_DEPTH + 2) {
        nested = json!({ "x": nested });
    }
    let mut doc = json!({ "base": {}, "dark": {} });
    doc["dark"]["deep"] = nested;
    assert!(palette_from_asset(&doc, ThemeMode::Dark).is_err(), "deep nesting fails closed");
}

#[test]
fn v2_bundled_asset_is_the_required_exact_bytes() {
    // The production loader reads V2_DEFAULT_ASSET. Pin those bytes to the
    // kit-verified copy of the pinned upstream default document
    // (packages/tui/src/theme/assets/v2/opencode.json at 450e7b9,
    // SHA256 2673cbe2e68c6eb8ae5477f6f06fd1676331084385017acbd3f367107bebe9f1,
    // recorded in the kit source-map.json) so a later edit cannot silently
    // drift the bytes actually loaded in production away from those tested.
    assert_eq!(
        V2_DEFAULT_ASSET.as_bytes(),
        include_str!("../assets/opencode-v2.json").as_bytes(),
        "bundled production V2 asset must equal the pinned exact-byte asset"
    );
    assert!(V2_DEFAULT_ASSET.ends_with('\n'), "required asset ends with a newline");
    let parsed: Value = serde_json::from_str(V2_DEFAULT_ASSET).expect("bundled asset parses");
    assert!(parsed.get("$schema").is_some());
    assert!(parsed.get("base").is_some());
    assert!(parsed.get("light").is_some());
    assert!(parsed.get("dark").is_some());
}

#[test]
fn v2_core_roles_preserve_all_hex_forms_and_alpha() {
    // Upstream accepts #RGB, #RGBA, #RRGGBB and #RRGGBBAA; `transparent` is
    // alpha 0. The V2 loader must resolve each through the REAL palette path
    // and preserve RGBA verbatim (audit THEME-07: alpha 0 is data, never
    // silently painted opaque). This exercises hex parsing through the same
    // `palette_from_asset` boundary the painter relies on, not `parse_color`
    // in isolation.
    let base_doc = json!({
        "base": {
            "background": {
                "base": "#aabbcc",
                "raised": { "base": "#111111", "high": "#222222" },
                "action": { "primary": { "base": "#333333", "$focused": "#444444" } }
            },
            "text": {
                "base": "#eeeeee",
                "muted": "#808080",
                "feedback": {
                    "error": { "base": "#e06c75" },
                    "warning": { "base": "#f5a742" },
                    "success": { "base": "#7fd88f" }
                }
            },
            "border": { "base": "#484848" }
        },
        "dark": { "hue": {} }
    });
    for (token, expected) in [
        ("#abc", [0xaa, 0xbb, 0xcc, 0xff]),
        ("#abcd", [0xaa, 0xbb, 0xcc, 0xdd]),
        ("#aabbcc", [0xaa, 0xbb, 0xcc, 0xff]),
        ("#aabbccdd", [0xaa, 0xbb, 0xcc, 0xdd]),
        ("transparent", [0, 0, 0, 0]),
    ] {
        let mut doc = base_doc.clone();
        doc["base"]["background"]["base"] = json!(token);
        let palette = palette_from_asset(&doc, ThemeMode::Dark)
            .unwrap_or_else(|error| panic!("{token} failed to resolve: {error}"));
        assert_eq!(palette.get(Slot::Background), expected, "{token} RGBA");
    }
}
}

// ── THEME-10: `opencode2` asset + experimental "new-designs" gate ───
//
// Upstream evidence: the temporary `opencode2` theme asset is imported at
// `packages/tui/src/theme/index.ts:5` and lazily parsed as the named
// `opencode2` document at `theme/index.ts:27-32` (`getOpenCode2Theme`, not
// part of `allThemes()`). The gate is `config/index.tsx:383-386`
// `useNewDesigns` (`config.data.experimental?.["new-designs"] === true`,
// record schema `config/index.tsx:247-248`). While gated,
// `context/theme.tsx:291-294` prepends `opencode2` to the available set and
// `:297-307` silently renders `opencode` for names outside that set.
#[cfg(test)]
mod theme10_new_designs_gate {
    use super::*;
    use serde_json::json;

    fn hex(token: &str) -> [u8; 4] {
        parse_color(token).expect("test hex token")
    }

    #[test]
    fn config_new_designs_matches_upstream_accessor() {
        /// config/index.tsx:383-386 — strict `=== true`.
        assert!(!config_new_designs(&json!({})));
        assert!(!config_new_designs(&json!({ "experimental": {} })));
        assert!(config_new_designs(&json!({ "experimental": { "new-designs": true } })));
        assert!(!config_new_designs(&json!({ "experimental": { "new-designs": false } })));
        assert!(!config_new_designs(&json!({ "experimental": { "new-designs": "true" } })));
        assert!(!config_new_designs(&json!({ "experimental": { "client-mcp": true } })));
        assert!(!config_new_designs(&json!([])));
    }

    #[test]
    fn config_tab_indicators_matches_upstream_accessor() {
        // config/index.tsx:199,336 + session-tabs.tsx:525: only the exact
        // literal "numbers" selects the numeric column; the default is "status".
        assert_eq!(config_tab_indicators(&json!({})), crate::native_tabs::TabIndicators::Status);
        assert_eq!(
            config_tab_indicators(&json!({ "tabs": {} })),
            crate::native_tabs::TabIndicators::Status
        );
        assert_eq!(
            config_tab_indicators(&json!({ "tabs": { "indicators": "numbers" } })),
            crate::native_tabs::TabIndicators::Numbers
        );
        assert_eq!(
            config_tab_indicators(&json!({ "tabs": { "indicators": "status" } })),
            crate::native_tabs::TabIndicators::Status
        );
        assert_eq!(
            config_tab_indicators(&json!({ "tabs": { "indicators": "Numbers" } })),
            crate::native_tabs::TabIndicators::Status,
            "only the exact lowercase literal counts"
        );
        assert_eq!(
            config_tab_indicators(&json!({ "tabs": { "indicators": true } })),
            crate::native_tabs::TabIndicators::Status
        );
        assert_eq!(config_tab_indicators(&json!([])), crate::native_tabs::TabIndicators::Status);
        assert!(!config_tab_indicators_present(&json!({})));
        assert!(!config_tab_indicators_present(&json!({ "tabs": {} })));
        assert!(config_tab_indicators_present(&json!({ "tabs": { "indicators": "numbers" } })));
    }

    #[test]
    fn opencode2_is_offered_only_while_gated() {
        /// theme/index.ts:27-32 + context/theme.tsx:291-294,297-307:
        /// without the gate `opencode2` is not an available source name.
        assert!(RuntimeTheme::named("opencode2", ThemeMode::Dark).is_none());
        assert!(RuntimeTheme::named_gated("opencode2", ThemeMode::Dark, false).is_none());
        let gated = RuntimeTheme::named_gated("opencode2", ThemeMode::Dark, true)
            .expect("opencode2 resolves while the experiment is on");
        assert_eq!(gated.name, "opencode2");
        assert_eq!(
            RuntimeTheme::named_gated("opencode", ThemeMode::Dark, false).map(|theme| theme.name),
            Some("opencode".to_owned())
        );
    }

    #[test]
    fn opencode2_asset_resolves_pinned_upstream_values() {
        /// Pinned `packages/tui/src/theme/assets/v2/opencode2.json` numbers:
        /// `background.base = $hue.neutral.900 -> $hue.gray.900`
        /// (dark #080808 / light #ffffff),
        /// `background.raised.base = $hue.neutral.700 -> $hue.gray.700`
        /// (dark #141414 / light #f2f2f2),
        /// `text.base = $hue.neutral.100 -> $hue.gray.100`
        /// (dark #ffffff / light #101010). Role paths per the v2 role table
        /// (`native_theme_runtime.rs:1368-1371`).
        let dark = RuntimeTheme::opencode2(ThemeMode::Dark).expect("dark resolves");
        assert_eq!(dark.palette.get(Slot::Background), hex("#080808"));
        assert_eq!(dark.palette.get(Slot::BackgroundPanel), hex("#141414"));
        assert_eq!(dark.palette.get(Slot::Text), hex("#ffffff"));
        let light = RuntimeTheme::opencode2(ThemeMode::Light).expect("light resolves");
        assert_eq!(light.palette.get(Slot::Background), hex("#ffffff"));
        assert_eq!(light.palette.get(Slot::BackgroundPanel), hex("#f2f2f2"));
        assert_eq!(light.palette.get(Slot::Text), hex("#101010"));
        /// Distinct from the shipped `opencode` default (THEME-10 asset).
        assert_ne!(dark.palette, Palette::opencode_dark());
        assert_ne!(light.palette, Palette::opencode_light());
    }

    #[test]
    fn default_and_new_designs_gate_names_independently() {
        // THEME-10 four-way matrix: the "new-designs" experiment toggles ONLY
        // the `opencode2` source. `opencode` is always available, and an
        // ungated `opencode2` renders `opencode` (upstream
        // `context/theme.tsx:291-307`).
        // default-designs x opencode
        let d_open = RuntimeTheme::named_gated("opencode", ThemeMode::Dark, false)
            .expect("opencode is always available");
        assert_eq!(d_open.name, "opencode");
        // new-designs x opencode
        let n_open = RuntimeTheme::named_gated("opencode", ThemeMode::Dark, true)
            .expect("opencode is always available");
        assert_eq!(n_open.name, "opencode");
        assert_eq!(d_open.palette, n_open.palette);
        // default-designs x opencode2 -> ungated, falls back to opencode
        assert!(RuntimeTheme::named_gated("opencode2", ThemeMode::Dark, false).is_none());
        // new-designs x opencode2 -> resolves as opencode2
        let n_2 = RuntimeTheme::named_gated("opencode2", ThemeMode::Dark, true)
            .expect("opencode2 resolves while gated");
        assert_eq!(n_2.name, "opencode2");
        assert_ne!(n_2.palette, d_open.palette);
    }

    #[test]
    fn default_and_new_designs_gate_names_independently_light() {
        // THEME-10 light-mode half of the four-way matrix (fixtures
        // `theme-combinations-light`). Same invariant as the dark test: the
        // "new-designs" experiment toggles ONLY the `opencode2` source;
        // `opencode` is always available and an ungated `opencode2` renders
        // `opencode` (upstream `context/theme.tsx:291-307`).
        // default-designs x opencode
        let d_open = RuntimeTheme::named_gated("opencode", ThemeMode::Light, false)
            .expect("opencode is always available");
        assert_eq!(d_open.name, "opencode");
        // new-designs x opencode
        let n_open = RuntimeTheme::named_gated("opencode", ThemeMode::Light, true)
            .expect("opencode is always available");
        assert_eq!(n_open.name, "opencode");
        assert_eq!(d_open.palette, n_open.palette);
        // default-designs x opencode2 -> ungated, falls back to opencode
        assert!(RuntimeTheme::named_gated("opencode2", ThemeMode::Light, false).is_none());
        // new-designs x opencode2 -> resolves as opencode2
        let n_2 = RuntimeTheme::named_gated("opencode2", ThemeMode::Light, true)
            .expect("opencode2 resolves while gated");
        assert_eq!(n_2.name, "opencode2");
        assert_ne!(n_2.palette, d_open.palette);
    }
}

// ── THEME-13: cached-palette cold start + persistence ──────────────────
#[cfg(test)]
mod theme13_palette_cache_tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    fn hex(token: &str) -> [u8; 4] {
        parse_color(token).expect("test hex token")
    }

    fn temp_dir() -> std::path::PathBuf {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "oc-theme13-rt-{}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn full_palette() -> TerminalPalette {
        TerminalPalette::new(
            Some(hex("#ffffff")),
            Some(hex("#101010")),
            (0..16u16).map(|index| [index as u8, 0, 0, 0x80]).collect(),
        )
    }

    /// The literal THEME-13 mechanism: a cached palette passed as
    /// `cold_start(Some(cached), ..)` paints a `system` theme on the very first
    /// frame (no OSC reply, no blocking wait), and a later `Usable` reply is
    /// persisted beside `theme_mode` without erasing the real indexed slots.
    #[test]
    fn theme13_some_cache_paints_first_frame_and_persists_reply() {
        crate::native_ui_preferences::clear_active_state_path();
        let dir = temp_dir();
        let path = dir.join("state/kv.json");
        crate::native_ui_preferences::UiPreferences::persist_theme(&path, Some("system")).unwrap();
        crate::native_ui_preferences::UiPreferences::persist_terminal_palette(&path, &full_palette())
            .unwrap();

        let mut probe = SystemThemeState::cold_start(Some(full_palette()), None, ThemeMode::Light)
            .with_cache_path(path.clone());
        assert!(!probe.uses_fallback(), "cached palette paints on first frame");
        let first = probe.system_theme().expect("system palette on first frame");
        assert_eq!(first.get(Slot::Primary), [6, 0, 0, 0x80]);
        assert_eq!(first.get(Slot::Error), [1, 0, 0, 0x80]);
        assert_eq!(first.get(Slot::Warning), [3, 0, 0, 0x80]);
        assert_eq!(first.get(Slot::Success), [2, 0, 0, 0x80]);
        assert_eq!(first.get(Slot::Background)[3], 0, "alpha 0 stays 0");
        assert_eq!(probe.mode(), ThemeMode::Dark, "cached dark bg wins over startup light");
        assert_eq!(probe.request_probe(), ProbeOutcome::Idle, "no query before paint");

        assert_eq!(probe.after_paint(), ProbeOutcome::Started);
        // Shipping OSC 10/11-only reply: updates fg/bg, keeps 16 real slots.
        assert_eq!(
            probe.palette_reply(TerminalPalette::new(
                Some(hex("#000000")),
                Some(hex("#fefefe")),
                Vec::new(),
            )),
            ProbeOutcome::Usable,
        );
        let retained = probe.cached().expect("palette retained on reply");
        assert_eq!(retained.palette.len(), 16);
        assert_eq!(retained.palette[6], [6, 0, 0, 0x80], "real accent slot survives");
        assert_eq!(retained.default_background, Some(hex("#fefefe")));
        let persisted = crate::native_ui_preferences::UiPreferences::cached_terminal_palette(&path)
            .expect("reply persisted next to theme_mode");
        assert_eq!(persisted.default_background, Some(hex("#fefefe")));
        assert_eq!(persisted.palette[6], [6, 0, 0, 0x80]);

        // Next cold start paints immediately with the persisted real palette;
        // its background is now the light `#fefefe` reported by the reply.
        let second = SystemThemeState::cold_start(Some(persisted), None, ThemeMode::Light);
        assert!(!second.uses_fallback());
        assert_eq!(second.mode(), ThemeMode::Light);

        std::fs::remove_dir_all(dir).unwrap();
        crate::native_ui_preferences::clear_active_state_path();
    }

    /// The codec is bounded and fail-closed: only the exact three-key shape is
    /// accepted, channels are integers 0..255, at most 16 slots, alpha 0 kept.
    #[test]
    fn theme13_palette_codec_is_bounded_and_fail_closed() {
        let palette = TerminalPalette::new(
            Some(hex("#ffffff")),
            Some(hex("#0a0a0a")),
            vec![hex("#000000"), hex("#800000"), hex("#008000")],
        );
        let encoded = palette.to_json();
        assert_eq!(TerminalPalette::from_json(&encoded).unwrap(), palette);
        assert_eq!(encoded["palette"].as_array().map_or(0, Vec::len), 3);

        let mut wrong_channels = encoded.clone();
        wrong_channels["palette"]
            .as_array_mut()
            .unwrap()
            .push(json!([1, 2, 3, 4, 5]));
        assert!(TerminalPalette::from_json(&wrong_channels).is_err());

        let mut unknown = encoded.clone();
        unknown["extra"] = json!(1);
        assert!(TerminalPalette::from_json(&unknown).is_err(), "unknown key refused");

        let mut too_large = encoded.clone();
        too_large["foreground"] = json!([0, 0, 0, 256]);
        assert!(TerminalPalette::from_json(&too_large).is_err());

        let mut negative = encoded.clone();
        negative["background"] = json!([0, 0, 0, -1]);
        assert!(TerminalPalette::from_json(&negative).is_err());

        assert!(TerminalPalette::from_json(&json!([])).is_err(), "root must be an object");
        let too_many = json!({
            "foreground": null,
            "background": null,
            "palette": (0..20).map(|_| json!([0, 0, 0, 255])).collect::<Vec<_>>(),
        });
        assert!(TerminalPalette::from_json(&too_many).is_err(), "at most 16 slots");
        let float_channel = json!({
            "foreground": [0, 0, 0, 1.5],
            "background": null,
            "palette": [],
        });
        assert!(TerminalPalette::from_json(&float_channel).is_err(), "integer channels only");
        let null_slot = json!({
            "foreground": null,
            "background": null,
            "palette": [null],
        });
        assert!(TerminalPalette::from_json(&null_slot).is_err(), "slots cannot be null");

        let transparent = TerminalPalette::new(
            Some([1, 2, 3, 0]),
            Some([4, 5, 6, 0]),
            vec![[7, 8, 9, 0]],
        );
        assert_eq!(
            TerminalPalette::from_json(&transparent.to_json()).unwrap(),
            transparent,
            "alpha 0 preserved through the codec"
        );
    }

    /// The 16-color query frame and the indexed-reply decoder are bounded.
    #[test]
    fn theme13_osc_query_and_reply_decode_are_bounded() {
        let frame = osc_palette_query_frame();
        assert!(frame.starts_with(b"\x1b]10;?\x07\x1b]11;?\x07"));
        assert!(frame.ends_with(b"\x1b]4;15;?\x07"));
        assert_eq!(frame.iter().filter(|byte| **byte == 7).count(), 18, "10/11 + 16 queries");

        let replies = [(3u16, [0x12u8, 0x34, 0x56, 0x80]), (99, [1, 2, 3, 4])];
        let decoded = TerminalPalette::from_osc_replies(
            Some(hex("#ffffff")),
            Some(hex("#0a0a0a")),
            &replies,
        );
        assert_eq!(decoded.palette.len(), 16);
        assert_eq!(decoded.palette[3], [0x12, 0x34, 0x56, 0x80]);
        assert_eq!(decoded.palette[0], ansi_to_rgba(0), "missing slot keeps ANSI default");
        assert_eq!(decoded.palette[15], ansi_to_rgba(15), "indexes bounded to 0..16");
        assert_eq!(decoded.default_foreground, Some(hex("#ffffff")));
        assert!(decoded.usable());
    }

    /// Real indexed OSC 4 slots drive the accent roles, survive a later partial
    /// reply, and are persisted for the next cold start with full 16-slot shape.
    #[test]
    fn theme13_osc4_slots_survive_partial_reply_and_cold_start() {
        crate::native_ui_preferences::clear_active_state_path();
        let dir = temp_dir();
        let path = dir.join("state/kv.json");

        let mut probe = SystemThemeState::cold_start(None, None, ThemeMode::Dark)
            .with_cache_path(path.clone());
        assert!(probe.uses_fallback(), "fresh install has no cache");
        assert_eq!(probe.after_paint(), ProbeOutcome::Started);
        let indexed = (0..16u16).map(|index| (index, [index as u8, 0, 0, 0x80])).collect::<Vec<_>>();
        assert_eq!(
            probe.palette_osc4_reply(Some(hex("#ffffff")), Some(hex("#101010")), &indexed),
            ProbeOutcome::Usable,
        );
        let live = probe.system_theme().expect("live system theme");
        assert_eq!(live.get(Slot::Primary), [6, 0, 0, 0x80]);
        assert_eq!(live.get(Slot::Error), [1, 0, 0, 0x80]);
        assert_eq!(live.get(Slot::Warning), [3, 0, 0, 0x80]);
        assert_eq!(live.get(Slot::Success), [2, 0, 0, 0x80]);

        // A later OSC 10/11-only reply updates fg/bg but keeps the real slots.
        assert_eq!(probe.request_probe(), ProbeOutcome::Started);
        assert_eq!(
            probe.palette_reply(TerminalPalette::new(
                Some(hex("#000000")),
                Some(hex("#eeeeee")),
                Vec::new(),
            )),
            ProbeOutcome::Usable,
        );
        let persisted = crate::native_ui_preferences::UiPreferences::cached_terminal_palette(&path)
            .expect("persisted palette");
        assert_eq!(persisted.palette.len(), 16);
        assert_eq!(persisted.palette[6], [6, 0, 0, 0x80]);
        assert_eq!(persisted.default_background, Some(hex("#eeeeee")));

        let second = SystemThemeState::cold_start(Some(persisted), None, ThemeMode::Light);
        assert!(!second.uses_fallback());
        assert_eq!(second.system_theme().unwrap().get(Slot::Primary), [6, 0, 0, 0x80]);

        std::fs::remove_dir_all(dir).unwrap();
        crate::native_ui_preferences::clear_active_state_path();
    }

    /// A `system` boot consumes the staged cache exactly once in the first
    /// `builtin_default` resolution; every later resolution stays the shipped
    /// default. Explicit non-system boots never consume it.
    #[test]
    fn theme13_builtin_default_consumes_cached_system_palette_once() {
        crate::native_ui_preferences::clear_active_state_path();
        let shipped = RuntimeTheme::builtin_default(ThemeMode::Dark);
        assert_eq!(shipped.name, "opencode");

        crate::native_ui_preferences::set_boot_cached_palette(Some(full_palette()));
        crate::native_ui_preferences::set_system_theme_active(true);

        let first = RuntimeTheme::builtin_default(ThemeMode::Light);
        assert_eq!(first.name, "system", "first frame paints the cached system palette");
        assert_eq!(first.mode, ThemeMode::Dark, "cached dark bg wins over startup light");
        assert_eq!(first.palette.get(Slot::Primary), [6, 0, 0, 0x80]);
        assert_eq!(first.palette.get(Slot::Background)[3], 0, "alpha 0 stays 0");

        let again = RuntimeTheme::builtin_default(ThemeMode::Dark);
        assert_eq!(again, shipped, "cache consumed once; later resolutions unchanged");
        crate::native_ui_preferences::clear_active_state_path();
    }
}
