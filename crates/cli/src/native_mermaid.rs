#![forbid(unsafe_code)]
//! Mermaid code-fence lifecycle for the native Markdown flow (package P13b).
//!
//! Scope and depth limit (explicit)
//! --------------------------------
//! This module models the **fence lifecycle only**: fence/language recognition,
//! info-string parsing, a bounded input, the deterministic fallback to the
//! plain code block, last-good/partial recovery, a render-output cache keyed by
//! `(source, width, theme)` and the row/cell footprint of the resulting block.
//!
//! [`CellDiagramPainter`] below is the live painter for all six kinds the
//! pinned TUI registers (`packages/merman/src/detect.ts:9-16`): a flowchart
//! rail layout, plus bounded, syntax-aware layouts for gantt, sequence, state,
//! gitGraph and timeline (MD-008). These are deliberately **bounded ports**,
//! not a copy of the upstream graph/dagre geometry: each kind parses its own
//! statement grammar, reports the 1-based offending line, and draws a
//! deterministic cell diagram inside the same canvas/width bounds. Without any
//! painter every fence falls back to the plain code block (fail-closed), which
//! is also what upstream does whenever the diagram cannot be produced.
//!
//! Block-scoped state (MD-008)
//! ---------------------------
//! Upstream's `lastGood` map (`packages/merman/src/markdown.ts:268-277`) is
//! keyed by the stable Markdown block id and lives as long as the renderable
//! does. [`MermaidBlockRenderers`] is the OC2 owner of that state: one
//! [`MermaidRenderer`] **per block id** across frames, so the render cache,
//! the streaming `lastGood` frame and the horizontal drag offset all persist
//! when the same block is repainted on a later frame.
//!
//! Evidence pins (OpenCode pin `450e7b92412c780a7b5a75226bb8d49aaca24e22`)
//! --------------------------------------------------------------------
//! * `packages/tui/src/plugin/builtins.ts:15,29` – the Merman plugin is a
//!   builtin.
//! * `packages/merman/src/plugin.ts:5-14` – registers the code-block renderer
//!   for the single language key `"mermaid"`.
//! * `packages/merman/src/detect.ts:9-16` – detection order: flowchart, gantt,
//!   gitGraph, sequence, state, timeline; unknown content yields `undefined`.
//! * Diagram header matchers:
//!   `flowchart/parser.ts:17,277-279`, `gantt/parser.ts:5,11-13`,
//!   `gitgraph/parser.ts:5,8-10`, `sequence/parser.ts:120-122`,
//!   `state/parser.ts:30-32,77-79`, `timeline/parser.ts:5,10-12`; blank lines
//!   and `%%` comments are skipped by `core/mermaid.ts:19-25`.
//! * `packages/merman/src/core/canvas.ts:43-56,79-82` – non-negative safe
//!   integer dimensions and the 250 000-cell canvas limit
//!   (`DiagramCanvasSizeError`).
//! * `packages/merman/src/diagnostics.ts:9-18` – `MermaidSyntaxError` carries a
//!   **1-based** `lineNumber` for the offending line.
//! * `packages/merman/src/markdown.ts:66-75` – the diagram renderable is
//!   `width: "100%"`, `height: prepared.height`, `wrapMode: "none"`,
//!   `selectable: false`, `marginTop: 1`.
//! * `packages/merman/src/markdown.ts:76-108` – left-button drag scrolls
//!   horizontally (`scrollX -= dx`), clears the selection on mouse-down and
//!   consumes only horizontal wheel scroll; vertical wheel passes through to
//!   the transcript.
//! * `packages/merman/src/markdown.ts:268-320` – the renderer: `lastGood` keyed
//!   by the stable default-render block id (`272-277`), configured
//!   `layoutMaxWidth` default 120 clamped to `ctx.width` (`279-281`), success
//!   path (`283-287`), syntax-error recovery (`289-315`) and size-error
//!   fallback (`316-318`).
//! * `packages/merman/src/markdown.ts:322-336` – `claimLastGood` copies the
//!   prepared diagram, stores it per block id and drops it when the owning
//!   renderable is destroyed (identity-checked microtask).
//! * `packages/merman/src/markdown.ts:298` – a syntax error on line <= 2, or
//!   with any non-blank line after it, falls back (renderer returns
//!   `undefined`, i.e. the normal code block); otherwise it retries the prefix
//!   `lines.slice(0, lineNumber - 1)` (`303`) and requires a non-zero height
//!   (`307`).
//!
//! The code-block fallback paints one row per source line; the Markdown flow
//! splits fence content the same way
//! (`crates/cli/src/native_markdown_flow.rs`, `fence_parts`).
//!
//! Integration notes for `native_markdown_flow`
//! --------------------------------------------
//! `MarkdownBlock` exposes `id` (stable block identity), `body`
//! (`BlockBody::Code { lines, lang }`, where `lines.join("\n")` is upstream
//! `token.text`) and `source_raw` (upstream `token.raw`). Call
//! [`MermaidFence::from_code_block`] with the block id, the fence language and
//! the joined code body, then [`MermaidRenderer::render`] with the current
//! terminal width. A [`MermaidOutcome::Fallback`] means: keep painting the
//! normal code block with the preserved source. A [`MermaidOutcome::Rendered`]
//! carries the footprint to reserve (see [`DiagramFrame::footprint_rows`])
//! and a [`DiagramViewport`] for drag/wheel scrolling.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

/// Upstream registers exactly this code-fence language
/// (`packages/merman/src/plugin.ts:8-13`).
pub const MERMAID_LANGUAGE: &str = "mermaid";
/// Default `layoutMaxWidth` (`packages/merman/src/markdown.ts:279-280`).
pub const DEFAULT_LAYOUT_MAX_WIDTH: usize = 120;
/// `MAX_DIAGRAM_CELLS` (`packages/merman/src/core/canvas.ts:43`).
pub const MAX_DIAGRAM_CELLS: usize = 250_000;
/// Diagram block `marginTop` (`packages/merman/src/markdown.ts:74`).
pub const DIAGRAM_MARGIN_TOP: usize = 1;
/// Bounded Mermaid source accepted by this module. Matches the Markdown flow
/// bound (`native_markdown_flow::MAX_FLOW_BYTES`); a larger fence fails closed.
pub const MAX_MERMAID_SOURCE_BYTES: usize = 64 * 1024;
/// Maximum cached render outputs (OC2 bound; upstream caches per block id).
pub const MAX_CACHE_ENTRIES: usize = 32;
/// Maximum retained last-good frames (OC2 bound; upstream uses one map entry
/// per live Markdown block).
pub const MAX_LAST_GOOD_BLOCKS: usize = 32;

/// Mermaid diagram kinds in upstream detection order (`detect.ts:9-16`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MermaidDiagramKind {
    Flowchart,
    Gantt,
    GitGraph,
    Sequence,
    State,
    Timeline,
}

impl MermaidDiagramKind {
    /// Upstream kind tag (`diagnostics.ts:1`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Flowchart => "flowchart",
            Self::Gantt => "gantt",
            Self::GitGraph => "gitGraph",
            Self::Sequence => "sequence",
            Self::State => "state",
            Self::Timeline => "timeline",
        }
    }
}

impl fmt::Display for MermaidDiagramKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ── Fence recognition and info-string parsing ─────────────────────────

/// Parsed opening fence line. `language` is the first info-string token,
/// lowercased, with `{`, `}` and `.` trimmed, matching the Markdown flow's
/// `fence_parts` (`Markdown.ts:1171-1186`: the painted content is
/// `token.text`, the info string is not painted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FenceInfo {
    pub marker: char,
    pub marker_len: usize,
    pub info: String,
    pub language: Option<String>,
}

/// Parse the opening fence line of `raw`. Returns `None` when the first line
/// is not a CommonMark fence opener (`<= 3` spaces indent, at least three
/// backticks or tildes).
#[must_use]
pub fn parse_fence_info(raw: &str) -> Option<FenceInfo> {
    let first = raw.split('\n').next().unwrap_or("").trim_end_matches('\r');
    let indent = first.len() - first.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let trimmed = first.trim_start_matches(' ');
    let marker = *trimmed.as_bytes().first()? as char;
    if marker != '`' && marker != '~' {
        return None;
    }
    let marker_len = trimmed
        .as_bytes()
        .iter()
        .take_while(|byte| **byte == marker as u8)
        .count();
    if marker_len < 3 {
        return None;
    }
    let info = trimmed[marker_len..].trim().to_owned();
    let language = canonical_language(&info);
    Some(FenceInfo {
        marker,
        marker_len,
        info,
        language,
    })
}

fn canonical_language(info: &str) -> Option<String> {
    let token = info.split_whitespace().next()?;
    let cleaned = token.trim_matches(['{', '}', '.']).to_ascii_lowercase();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

/// True when `language` is the Mermaid fence language (case-insensitive).
#[must_use]
pub fn accepts_language(language: &str) -> bool {
    canonical_language(language).is_some_and(|language| language == MERMAID_LANGUAGE)
}

// ── Detection ─────────────────────────────────────────────────────────

/// First non-blank, non-`%%` line, trimmed (`core/mermaid.ts:19-25`).
#[must_use]
pub fn first_meaningful_line(source: &str) -> Option<&str> {
    source
        .split('\n')
        .map(|line| line.trim_end_matches('\r').trim())
        .find(|line| !line.is_empty() && !line.starts_with("%%"))
}

fn word_and_tail(line: &str) -> (&str, Option<&str>) {
    match line.find(char::is_whitespace) {
        Some(index) => (&line[..index], Some(line[index..].trim_start())),
        None => (line, None),
    }
}

fn is_flowchart_header(line: &str) -> bool {
    // /^(flowchart|graph)(?:\s+(TB|TD|BT|LR|RL))?$/i (`flowchart/parser.ts:17`)
    let (head, tail) = word_and_tail(line);
    if !head.eq_ignore_ascii_case("flowchart") && !head.eq_ignore_ascii_case("graph") {
        return false;
    }
    match tail {
        None => true,
        Some(direction) => matches!(
            direction.to_ascii_uppercase().as_str(),
            "TB" | "TD" | "BT" | "LR" | "RL"
        ),
    }
}

fn is_gantt_header(line: &str) -> bool {
    // /^gantt$/i (`gantt/parser.ts:5`)
    line.eq_ignore_ascii_case("gantt")
}

fn is_gitgraph_header(line: &str) -> bool {
    // /^gitGraph(?:\s+(LR|TB|BT))?\s*:?$/i (`gitgraph/parser.ts:5`)
    let line = line.trim();
    let line = line.trim_end_matches(':').trim_end();
    let (head, tail) = word_and_tail(line);
    if !head.eq_ignore_ascii_case("gitgraph") {
        return false;
    }
    match tail {
        None => true,
        Some(direction) => matches!(direction.trim().to_ascii_uppercase().as_str(), "LR" | "TB" | "BT"),
    }
}

fn is_sequence_header(line: &str) -> bool {
    // `sequence/parser.ts:120-122` compares the lowercased line.
    line.trim().eq_ignore_ascii_case("sequencediagram")
}

fn is_state_header(line: &str) -> bool {
    // `state/parser.ts:30-32`
    let line = line.trim();
    line.eq_ignore_ascii_case("statediagram-v2") || line.eq_ignore_ascii_case("statediagram")
}

fn is_timeline_header(line: &str) -> bool {
    // /^timeline(?:\s+(TD|LR))?$/i (`timeline/parser.ts:5`)
    let (head, tail) = word_and_tail(line.trim());
    if !head.eq_ignore_ascii_case("timeline") {
        return false;
    }
    match tail {
        None => true,
        Some(direction) => matches!(direction.to_ascii_uppercase().as_str(), "TD" | "LR"),
    }
}

/// Mirrors `detectMermaidDiagram` including its precedence
/// (`packages/merman/src/detect.ts:9-16`). Only headers are inspected; the
/// body grammar is the painter's concern.
#[must_use]
pub fn detect_kind(source: &str) -> Option<MermaidDiagramKind> {
    let line = first_meaningful_line(source)?;
    if is_flowchart_header(line) {
        Some(MermaidDiagramKind::Flowchart)
    } else if is_gantt_header(line) {
        Some(MermaidDiagramKind::Gantt)
    } else if is_gitgraph_header(line) {
        Some(MermaidDiagramKind::GitGraph)
    } else if is_sequence_header(line) {
        Some(MermaidDiagramKind::Sequence)
    } else if is_state_header(line) {
        Some(MermaidDiagramKind::State)
    } else if is_timeline_header(line) {
        Some(MermaidDiagramKind::Timeline)
    } else {
        None
    }
}

// ── Fence value object ────────────────────────────────────────────────

/// One Mermaid fence handed to the renderer. Owns a bounded copy of the
/// source so that fallback and last-good frames can preserve it verbatim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MermaidFence {
    /// Stable Markdown block identity (`MarkdownBlock.id`; upstream
    /// `context.defaultRender()?.id`, `markdown.ts:276-277`).
    pub block_id: usize,
    /// Canonical lowercased language token (`"mermaid"`).
    pub language: String,
    /// `token.text`: fence content without the fence lines and info string.
    pub source: String,
    /// Original source length in bytes (may exceed `source.len()`).
    pub total_bytes: usize,
    /// True when `source` was clipped at `MAX_MERMAID_SOURCE_BYTES`.
    pub truncated: bool,
}

impl MermaidFence {
    /// Build a fence from the flow's code-block fields. Returns `None` when
    /// the language is not `mermaid`, so the caller can keep the plain code
    /// block without consulting a renderer.
    #[must_use]
    pub fn from_code_block(info_language: Option<&str>, source: &str, block_id: usize) -> Option<Self> {
        let language = canonical_language(info_language?)?;
        if language != MERMAID_LANGUAGE {
            return None;
        }
        let total_bytes = source.len();
        let (source, truncated) = clip_source(source);
        Some(Self {
            block_id,
            language,
            total_bytes,
            source,
            truncated,
        })
    }

    /// True when the fence is larger than the accepted bound.
    #[must_use]
    pub fn exceeds_bound(&self) -> bool {
        self.truncated
    }
}

fn clip_source(source: &str) -> (String, bool) {
    if source.len() <= MAX_MERMAID_SOURCE_BYTES {
        return (source.to_owned(), false);
    }
    let mut end = MAX_MERMAID_SOURCE_BYTES;
    while end > 0 && !source.is_char_boundary(end) {
        end -= 1;
    }
    (source[..end].to_owned(), true)
}

// ── Theme key ─────────────────────────────────────────────────────────

/// Color mode (`packages/merman/src/palette.ts:69-80`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ColorMode {
    Dark,
    Light,
}

/// Cache identity of the resolved diagram palette. The real palette is derived
/// from theme RGBA tokens (`palette.ts:5-45`, `69-80`); this module keeps only
/// the stable identity used as the cache key and deliberately does not resolve
/// colors.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MermaidTheme {
    pub name: String,
    pub mode: ColorMode,
}

impl MermaidTheme {
    #[must_use]
    pub fn new(name: impl Into<String>, mode: ColorMode) -> Self {
        Self {
            name: name.into(),
            mode,
        }
    }

    #[must_use]
    pub fn dark(name: impl Into<String>) -> Self {
        Self::new(name, ColorMode::Dark)
    }

    #[must_use]
    pub fn light(name: impl Into<String>) -> Self {
        Self::new(name, ColorMode::Light)
    }

    /// Stable cache identity.
    #[must_use]
    pub fn id(&self) -> String {
        let mode = match self.mode {
            ColorMode::Dark => "dark",
            ColorMode::Light => "light",
        };
        format!("{}/{mode}", self.name)
    }
}

impl Default for MermaidTheme {
    fn default() -> Self {
        Self::dark("opencode")
    }
}

// ── Painter boundary ──────────────────────────────────────────────────

/// Request handed to the painter. `width` is the effective layout width
/// (`min(layoutMaxWidth, terminal width)`, `markdown.ts:279-281`).
#[derive(Clone, Copy, Debug)]
pub struct DiagramRequest<'a> {
    pub kind: MermaidDiagramKind,
    pub source: &'a str,
    pub width: usize,
    pub theme: &'a MermaidTheme,
}

/// Geometry returned by a painter: the canvas size only. Glyph cells are the
/// painter's business (and are not modelled here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiagramFrameSize {
    pub width: usize,
    pub height: usize,
}

impl DiagramFrameSize {
    #[must_use]
    pub const fn new(width: usize, height: usize) -> Self {
        Self { width, height }
    }
}

/// Painter failure, mirroring the two upstream exception classes plus a
/// fail-closed "no renderer configured" state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MermaidFailure {
    /// `MermaidSyntaxError` (`diagnostics.ts:9-18`); `line` is 1-based.
    UnsupportedSyntax { line: usize },
    /// `DiagramCanvasSizeError` (`core/canvas.ts:45-57`).
    CanvasTooLarge { width: usize, height: usize },
    /// No painter is installed; the fence must keep its code-block form.
    Unavailable,
}

/// Diagram renderer boundary. Implementations own Mermaid parsing/drawing;
/// this module owns everything else.
pub trait DiagramPainter {
    fn paint(&self, request: &DiagramRequest<'_>) -> Result<DiagramFrameSize, MermaidFailure>;
}

/// Fail-closed painter: every fence falls back to the plain code block.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoDiagramPainter;

impl DiagramPainter for NoDiagramPainter {
    fn paint(&self, _request: &DiagramRequest<'_>) -> Result<DiagramFrameSize, MermaidFailure> {
        Err(MermaidFailure::Unavailable)
    }
}

// ── OC2 live painter ──────────────────────────────────────────────────

/// OC2's live [`DiagramPainter`] for the native transcript. The renderer owns
/// the fence lifecycle (detection, cache, recovery); this painter owns the
/// glyphs: a detected flowchart is laid out on a bounded ASCII rail grid, and
/// the five other detected kinds (gantt, sequenceDiagram, stateDiagram-v2,
/// gitGraph, timeline) each get a bounded, syntax-aware layout
/// ([`layout_diagram`]). A syntax error in the chosen layout is reported as
/// [`MermaidFailure::UnsupportedSyntax`] with its 1-based line, so the
/// renderer's prefix/`lastGood` recovery (`markdown.ts:289-318`) applies; when
/// recovery also fails the fence keeps the plain code block.
#[derive(Clone, Copy, Debug, Default)]
pub struct CellDiagramPainter;

impl DiagramPainter for CellDiagramPainter {
    fn paint(&self, request: &DiagramRequest<'_>) -> Result<DiagramFrameSize, MermaidFailure> {
        let rows = layout_diagram(request)?;
        Ok(DiagramFrameSize {
            width: rows.iter().map(|row| row.chars().count()).max().unwrap_or(0),
            height: rows.len(),
        })
    }
}

impl CellDiagramPainter {
    /// Glyph rows of the same deterministic layout [`DiagramPainter::paint`]
    /// sized. The live view calls this after a `Rendered` frame and paints
    /// one row per line, replacing the fence code block entirely.
    #[must_use]
    pub fn cells(&self, request: &DiagramRequest<'_>) -> Option<Vec<String>> {
        layout_diagram(request).ok()
    }
}

#[derive(Clone, Debug)]
struct FlowNode {
    id: String,
    label: String,
    level: usize,
}

#[derive(Clone, Copy, Debug)]
struct FlowEdge {
    from: usize,
    to: usize,
}

fn flow_failure(line: usize) -> MermaidFailure {
    MermaidFailure::UnsupportedSyntax { line }
}

/// Header line: `flowchart` or `graph`, optionally with one of the five
/// direction tokens (`flowchart/parser.ts:17,277-279`).
fn parse_flow_header(line: &str) -> Option<()> {
    let mut tokens = line.split_whitespace();
    match tokens.next()? {
        "flowchart" | "graph" => {}
        _ => return None,
    }
    match tokens.next() {
        None => Some(()),
        Some("TD" | "TB" | "BT" | "LR" | "RL") if tokens.next().is_none() => Some(()),
        _ => None,
    }
}

/// Node statement: `ID`, `ID[label]`, `ID{label}` or `ID(label)`
/// (`flowchart/parser.ts` node shapes). Unclosed wrappers and trailing junk
/// fail closed with the 1-based line number (`diagnostics.ts:9-18`).
fn parse_flow_node(text: &str, line: usize) -> Result<(String, String), MermaidFailure> {
    let text = text.trim();
    let id_len: usize = text
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .map(char::len_utf8)
        .sum();
    if id_len == 0 {
        return Err(flow_failure(line));
    }
    let id = text[..id_len].to_owned();
    let rest = &text[id_len..];
    let label = match rest.chars().next() {
        None => id.clone(),
        Some(open @ ('[' | '{' | '(')) => {
            let close = match open {
                '[' => ']',
                '{' => '}',
                _ => ')',
            };
            let body = rest
                .strip_prefix(open)
                .and_then(|inner| inner.strip_suffix(close))
                .ok_or_else(|| flow_failure(line))?;
            let body = body.trim();
            if body.is_empty() {
                id.clone()
            } else {
                body.to_owned()
            }
        }
        Some(_) => return Err(flow_failure(line)),
    };
    Ok((id, label))
}

/// Exclusive end of an arrow starting at `start`, or `None`. Accepts `-->`,
/// `==>`, `-.->`, `->`, longer dash/equal/dot runs ending in `>` and open
/// links of three or more dashes (`---`).
fn arrow_end_at(bytes: &[u8], start: usize) -> Option<usize> {
    let mut end = start;
    let mut dashes = 0usize;
    let mut dots = 0usize;
    while let Some(&byte) = bytes.get(end) {
        match byte {
            b'-' => dashes += 1,
            b'.' => dots += 1,
            b'=' => {}
            _ => break,
        }
        end += 1;
    }
    if dashes + dots == 0 {
        return None;
    }
    if bytes.get(end) == Some(&b'>') {
        return Some(end + 1);
    }
    if dots == 0 && dashes >= 3 {
        return Some(end);
    }
    None
}

/// One statement line: either a chain `A[Label] --> B{Label}` or a bare
/// `ID[Label]` definition. Everything else fails closed.
fn parse_flow_statement(
    line: &str,
    number: usize,
    nodes: &mut Vec<FlowNode>,
    edges: &mut Vec<FlowEdge>,
) -> Result<(), MermaidFailure> {
    let bytes = line.as_bytes();
    let mut segments: Vec<(String, String)> = Vec::new();
    let mut segment_start = 0usize;
    let mut scan = 0usize;
    while scan < bytes.len() {
        if let Some(end) = arrow_end_at(bytes, scan) {
            let text = &line[segment_start..scan];
            let text = text.trim_matches(['-', '.', '=', ' ']);
            segments.push(parse_flow_node(text, number)?);
            scan = end;
            segment_start = end;
        } else {
            scan += 1;
        }
    }
    let text = &line[segment_start..];
    let text = text.trim_matches(['-', '.', '=', ' ']);
    segments.push(parse_flow_node(text, number)?);

    if let [single] = segments.as_slice() {
        flow_node_index(nodes, single.0.clone(), single.1.clone());
    } else {
        for window in segments.windows(2) {
            let from = flow_node_index(nodes, window[0].0.clone(), window[0].1.clone());
            let to = flow_node_index(nodes, window[1].0.clone(), window[1].1.clone());
            if from != to {
                edges.push(FlowEdge { from, to });
            }
        }
    }
    Ok(())
}

/// First-seen node index for `id`; a later wrapped definition upgrades a bare
/// id's label.
fn flow_node_index(nodes: &mut Vec<FlowNode>, id: String, label: String) -> usize {
    if let Some(existing) = nodes.iter().position(|node| node.id == id) {
        if nodes[existing].label == nodes[existing].id && label != id {
            nodes[existing].label = label;
        }
        existing
    } else {
        nodes.push(FlowNode { id: id.clone(), label, level: 0 });
        nodes.len() - 1
    }
}

/// Longest-path level assignment; cycles are clamped so the fixpoint
/// terminates within a bounded pass count.
fn assign_flow_levels(nodes: &mut [FlowNode], edges: &[FlowEdge]) {
    let cap = nodes.len().min(512);
    let passes = nodes.len().min(256).max(1);
    for _ in 0..passes {
        let mut changed = false;
        for edge in edges {
            if edge.from == edge.to {
                continue;
            }
            let next = (nodes[edge.from].level + 1).min(cap);
            if next > nodes[edge.to].level {
                nodes[edge.to].level = next;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// ponytail: single longest-path rail layout with straight connector rails,
/// not a dagre clone; multi-level edges drop their intermediate rails and
/// label cell widths are char-counted. Add real routing only when upstream
/// geometry parity demands it.
fn compose_flow(nodes: &[FlowNode], edges: &[FlowEdge], width: usize) -> Vec<String> {
    let width = width.max(1);
    let gap = 2usize;
    let max_level = nodes.iter().map(|node| node.level).max().unwrap_or(0);

    // Phase 1: box runs and box centers per level. Cells are bounded by the
    // layout width, so a box that no longer fits is dropped.
    let mut level_boxes: Vec<Vec<(usize, usize, String)>> = Vec::with_capacity(max_level + 1);
    let mut level_centers: Vec<Vec<Option<usize>>> = Vec::with_capacity(max_level + 1);
    for level in 0..=max_level {
        let members: Vec<usize> = nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.level == level)
            .map(|(index, _)| index)
            .collect();
        let mut centers = vec![None; nodes.len()];
        let mut boxes: Vec<(usize, usize, String)> = Vec::new();
        if !members.is_empty() {
            let count = members.len();
            let available = width.saturating_sub(gap * (count - 1));
            let label_limit = (available / count).saturating_sub(4).max(1);
            let mut x = 0usize;
            for index in members.iter().copied() {
                let label = clip_label(&nodes[index].label, label_limit);
                let box_width = label.chars().count() + 4;
                if x + box_width > width {
                    break;
                }
                centers[index] = Some(x + box_width / 2);
                boxes.push((x, box_width, label));
                x += box_width + gap;
            }
        }
        level_boxes.push(boxes);
        level_centers.push(centers);
    }

    // Phase 2: emit one box line pair per level with connector rails between.
    let mut rows: Vec<String> = Vec::with_capacity(max_level * 3 + 2);
    for level in 0..=max_level {
        let boxes = &level_boxes[level];
        let mut top = vec![' '; width];
        let mut body = vec![' '; width];
        for (start, box_width, label) in boxes.iter() {
            let end = (*start + *box_width).min(width);
            if end - start < 2 {
                continue;
            }
            top[*start] = '+';
            top[end - 1] = '+';
            for fill in *start + 1..end - 1 {
                top[fill] = '-';
            }
            body[*start] = '|';
            body[end - 1] = '|';
            let inner = end - *start - 2;
            let text: Vec<char> = clip_label(label, inner).chars().collect();
            let left = inner.saturating_sub(text.len()) / 2;
            for (offset, glyph) in text.into_iter().enumerate() {
                body[*start + 1 + left + offset] = glyph;
            }
        }
        rows.push(buffer_to_row(top));
        rows.push(buffer_to_row(body));
        if level == max_level {
            break;
        }
        let centers = &level_centers[level];
        let next_centers = &level_centers[level + 1];
        let mut rail = vec![' '; width];
        for edge in edges {
            if nodes[edge.from].level == level {
                if let Some(center) = centers[edge.from] {
                    rail[center.min(width - 1)] = '|';
                }
            }
            if nodes[edge.from].level == level && nodes[edge.to].level == level + 1 {
                if let Some(center) = next_centers[edge.to] {
                    rail[center.min(width - 1)] = 'v';
                }
            }
        }
        rows.push(buffer_to_row(rail));
    }
    rows
}

fn clip_label(label: &str, limit: usize) -> String {
    label.chars().take(limit).collect()
}

fn buffer_to_row(buffer: Vec<char>) -> String {
    let row: String = buffer.into_iter().collect();
    row.trim_end().to_owned()
}

/// Lay `request.source` out as diagram rows. `None`-producing failures carry
/// the 1-based offending line; a header-only fence yields no rows so the
/// renderer falls back to the code block (`markdown.ts:307`).
fn layout_diagram(request: &DiagramRequest<'_>) -> Result<Vec<String>, MermaidFailure> {
    match request.kind {
        MermaidDiagramKind::Flowchart => layout_flowchart(request),
        MermaidDiagramKind::Gantt => layout_gantt(request),
        MermaidDiagramKind::GitGraph => layout_git_graph(request),
        MermaidDiagramKind::Sequence => layout_sequence(request),
        MermaidDiagramKind::State => layout_state(request),
        MermaidDiagramKind::Timeline => layout_timeline(request),
    }
}

/// Flowchart rail layout (original OC2 painter).
fn layout_flowchart(request: &DiagramRequest<'_>) -> Result<Vec<String>, MermaidFailure> {
    let mut nodes: Vec<FlowNode> = Vec::new();
    let mut edges: Vec<FlowEdge> = Vec::new();
    let mut header_seen = false;
    for (index, raw_line) in request.source.split('\n').enumerate() {
        let number = index + 1;
        let trimmed = raw_line.trim_end_matches('\r').trim();
        // Blank lines and comments are skipped (`core/mermaid.ts:19-25`).
        if trimmed.is_empty() || trimmed.starts_with("%%") {
            continue;
        }
        if !header_seen {
            parse_flow_header(trimmed).ok_or_else(|| flow_failure(number))?;
            header_seen = true;
            continue;
        }
        parse_flow_statement(trimmed, number, &mut nodes, &mut edges)?;
    }
    if nodes.is_empty() {
        return Ok(Vec::new());
    }
    assign_flow_levels(&mut nodes, &edges);
    Ok(compose_flow(&nodes, &edges, request.width))
}

// ── Shared layout helpers ─────────────────────────────────────────────

/// Right-pad `text` to `width` cells (the text is clipped first).
fn pad_right(text: &str, width: usize) -> String {
    let mut value = clip_label(text, width);
    value.push_str(&" ".repeat(width.saturating_sub(value.chars().count())));
    value
}

/// Push one bounded row: trailing blanks are never painted, and the row is
/// clipped to the layout width.
fn push_row(rows: &mut Vec<String>, text: &str, width: usize) {
    rows.push(clip_label(text.trim_end(), width));
}

/// First word plus its optional tail (same split as [`word_and_tail`]).
fn head_lower(line: &str) -> String {
    word_and_tail(line).0.to_ascii_lowercase()
}

fn is_tag(field: &str) -> bool {
    matches!(
        field.to_ascii_lowercase().as_str(),
        "done" | "active" | "crit" | "milestone" | "vert"
    )
}

// ── gantt ─────────────────────────────────────────────────────────────
//
// Grammar subset (`packages/mermaid/src/gantt/parser.ts`): `title`, the
// formatting/directive lines, `section` headings and
// `label : [tag,] [id,] [start,] end` task statements. Durations are
// `N[d|w|h|m|s]`; `after <id>` starts a task when another ends; two dates
// give an explicit span. Anything else on a task line fails closed with the
// 1-based line number (`diagnostics.ts:9-18`), which drives the renderer's
// prefix/streaming recovery.

#[derive(Clone, Debug)]
struct GanttTask {
    label: String,
    start: usize,
    days: usize,
}

fn parse_gantt_day(field: &str) -> Option<usize> {
    let mut parts = field.trim().split('-');
    let year: usize = parts.next()?.parse().ok()?;
    let month: usize = parts.next()?.parse().ok()?;
    let day: usize = parts.next()?.parse().ok()?;
    if parts.next().is_some() || month == 0 || month > 12 || day == 0 || day > 31 {
        return None;
    }
    Some(year * 372 + month * 31 + day)
}

fn parse_gantt_duration(field: &str) -> Option<usize> {
    let field = field.trim();
    let digits: String = field.chars().take_while(|ch: &char| ch.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let value: usize = digits.parse().ok()?;
    match field[digits.len()..].trim() {
        "" | "d" | "D" => Some(value.max(1)),
        "w" | "W" => Some((value.saturating_mul(7)).max(1)),
        // Sub-day units collapse to one layout tick (bounded port).
        "h" | "H" | "m" | "M" | "s" | "S" => Some(1),
        _ => None,
    }
}

fn parse_gantt(source: &str) -> Result<(Option<String>, Vec<GanttTask>), MermaidFailure> {
    let mut title: Option<String> = None;
    let mut tasks: Vec<GanttTask> = Vec::new();
    let mut ids: Vec<(String, usize, usize)> = Vec::new();
    let mut cursor = 0usize;
    let mut base_day: Option<usize> = None;
    let mut header_seen = false;
    for (index, raw) in source.split('\n').enumerate() {
        let number = index + 1;
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        if !header_seen {
            if !is_gantt_header(line) {
                return Err(flow_failure(number));
            }
            header_seen = true;
            continue;
        }
        match head_lower(line).as_str() {
            "title" => {
                let text = word_and_tail(line).1.unwrap_or("").trim();
                title = (!text.is_empty()).then(|| text.to_owned());
                continue;
            }
            "dateformat" | "axisformat" | "tickinterval" | "excludes" | "todaymarker"
            | "weekday" | "weekend" | "acctitle" | "accdescr" | "section" => continue,
            _ => {}
        }
        let Some((label, fields)) = line.split_once(':') else {
            return Err(flow_failure(number));
        };
        let label = label.trim();
        if label.is_empty() {
            return Err(flow_failure(number));
        }
        let mut date_start: Option<usize> = None;
        let mut date_end: Option<usize> = None;
        let mut duration: Option<usize> = None;
        let mut after: Option<String> = None;
        let mut id: Option<String> = None;
        for field in fields.split(',') {
            let field = field.trim();
            if field.is_empty() {
                continue;
            }
            let lower = field.to_ascii_lowercase();
            if let Some(reference) = lower.strip_prefix("after ") {
                after = Some(reference.trim().to_owned());
            } else if let Some(day) = parse_gantt_day(field) {
                let base = *base_day.get_or_insert(day);
                let offset = day.saturating_sub(base);
                if date_start.is_none() && date_end.is_none() {
                    date_start = Some(offset);
                } else {
                    date_end = Some(offset);
                }
            } else if let Some(days) = parse_gantt_duration(field) {
                duration = Some(days);
            } else if !is_tag(field) && id.is_none() {
                id = Some(field.to_owned());
            }
        }
        let start = if let Some(reference) = after {
            ids.iter()
                .find(|(known, _, _)| *known == reference)
                .map(|(_, start, days)| *start + *days)
                .ok_or_else(|| flow_failure(number))?
        } else if let Some(start) = date_start {
            start
        } else {
            cursor
        };
        let days = match (date_end, duration) {
            (Some(end), _) if end > start => end - start,
            (_, Some(days)) => days,
            (Some(_), None) => 1,
            (None, None) => return Err(flow_failure(number)),
        };
        let id = id.unwrap_or_else(|| format!("task{number}"));
        ids.push((id, start, days));
        cursor = cursor.max(start + days);
        tasks.push(GanttTask {
            label: label.to_owned(),
            start,
            days,
        });
    }
    Ok((title, tasks))
}

fn compose_gantt(title: Option<&str>, tasks: &[GanttTask], width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut header = String::from("gantt");
    if let Some(title) = title {
        header.push(' ');
        header.push_str(title);
    }
    let mut rows: Vec<String> = Vec::new();
    push_row(&mut rows, &header, width);
    push_row(&mut rows, &"─".repeat(width), width);
    if tasks.is_empty() {
        push_row(&mut rows, "no tasks", width);
        return rows;
    }
    let label_width = tasks
        .iter()
        .map(|task| task.label.chars().count())
        .max()
        .unwrap_or(1)
        .min(width.saturating_sub(4))
        .max(1);
    let bar_width = width.saturating_sub(label_width + 2).max(1);
    let span = tasks
        .iter()
        .map(|task| task.start + task.days)
        .max()
        .unwrap_or(1)
        .max(1);
    for task in tasks {
        let mut line = pad_right(&task.label, label_width);
        line.push(' ');
        line.push('│');
        let start = task.start.saturating_mul(bar_width) / span;
        let length = (task.days.saturating_mul(bar_width) / span).max(1);
        let end = (start + length).min(bar_width);
        let mut bar = vec![' '; bar_width];
        for cell in bar.iter_mut().take(end).skip(start) {
            *cell = '█';
        }
        line.extend(bar);
        push_row(&mut rows, &line, width);
    }
    rows
}

/// gantt layout (`packages/mermaid/src/gantt/parser.ts`).
fn layout_gantt(request: &DiagramRequest<'_>) -> Result<Vec<String>, MermaidFailure> {
    let width = request.width.max(1);
    let (title, tasks) = parse_gantt(request.source)?;
    Ok(compose_gantt(title.as_deref(), &tasks, width))
}

// ── sequenceDiagram ───────────────────────────────────────────────────
//
// Grammar subset (`packages/mermaid/src/sequence/parser.ts`):
// `participant|actor <id> as <label>`, message statements
// `A <arrow> B: text` (solid `->`/`->>`/`-)` and dashed `-->`/`-->>`/`--x`),
// `Note over|left of|right of A[,B]: text` and the block/activation control
// lines, which are accepted and do not paint.

#[derive(Clone, Debug)]
struct SeqMessage {
    from: String,
    to: String,
    text: String,
    dashed: bool,
    note: bool,
}

fn sequence_participant(line: &str) -> Option<(String, String)> {
    let (head, tail) = word_and_tail(line);
    if !head.eq_ignore_ascii_case("participant") && !head.eq_ignore_ascii_case("actor") {
        return None;
    }
    let tail = tail?;
    let (alias, label) = match tail.split_once(" as ") {
        Some((alias, label)) => (alias.trim(), label.trim()),
        None => (tail.trim(), tail.trim()),
    };
    if alias.is_empty() {
        return None;
    }
    Some((
        alias.to_owned(),
        if label.is_empty() { alias.to_owned() } else { label.to_owned() },
    ))
}

fn parse_sequence_arrow(line: &str) -> Option<(String, String, String, bool)> {
    let bytes = line.as_bytes();
    let mut index = 0;
    while index + 1 < bytes.len() {
        if bytes[index] == b'-' {
            let mut cursor = index;
            while cursor < bytes.len() && bytes[cursor] == b'-' {
                cursor += 1;
            }
            let dashes = cursor - index;
            if cursor < bytes.len() && matches!(bytes[cursor], b'>' | b'x' | b')') {
                let mut end = cursor + 1;
                if bytes[cursor] == b'>' && bytes.get(end) == Some(&b'>') {
                    end += 1;
                }
                let sender = line[..index].trim();
                if sender.is_empty() {
                    return None;
                }
                let rest = line[end..].trim_start();
                let rest = rest
                    .strip_prefix('+')
                    .or_else(|| rest.strip_prefix('-'))
                    .unwrap_or(rest)
                    .trim_start();
                let (receiver, text) = rest.split_once(':')?;
                let receiver = receiver.trim();
                if receiver.is_empty() {
                    return None;
                }
                return Some((
                    sender.to_owned(),
                    receiver.to_owned(),
                    text.trim().to_owned(),
                    dashes >= 2,
                ));
            }
        }
        index += 1;
    }
    None
}

fn parse_sequence_note(line: &str) -> Option<(String, String, String)> {
    let lower = line.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("note over ")
        .map(|_| &line["note over ".len()..])
        .or_else(|| {
            lower
                .strip_prefix("note left of ")
                .map(|_| &line["note left of ".len()..])
        })
        .or_else(|| {
            lower
                .strip_prefix("note right of ")
                .map(|_| &line["note right of ".len()..])
        })?;
    let (targets, text) = rest.split_once(':')?;
    let mut names = targets.split(',').map(str::trim).filter(|name| !name.is_empty());
    let from = names.next()?.to_owned();
    let to = names.next().map_or_else(|| from.clone(), str::to_owned);
    Some((from, to, text.trim().to_owned()))
}

fn is_sequence_control(line: &str) -> bool {
    matches!(
        head_lower(line).as_str(),
        "loop"
            | "alt"
            | "else"
            | "opt"
            | "par"
            | "and"
            | "end"
            | "rect"
            | "critical"
            | "break"
            | "activate"
            | "deactivate"
            | "destroy"
            | "autonumber"
            | "title"
            | "acctitle"
            | "accdescr"
            | "box"
    )
}

fn parse_sequence(
    source: &str,
) -> Result<(Option<String>, Vec<(String, String)>, Vec<SeqMessage>), MermaidFailure> {
    let mut title: Option<String> = None;
    let mut participants: Vec<(String, String)> = Vec::new();
    let mut messages: Vec<SeqMessage> = Vec::new();
    let mut header_seen = false;
    for (index, raw) in source.split('\n').enumerate() {
        let number = index + 1;
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        if !header_seen {
            if !is_sequence_header(line) {
                return Err(flow_failure(number));
            }
            header_seen = true;
            continue;
        }
        if let Some((alias, label)) = sequence_participant(line) {
            if !participants.iter().any(|(known, _)| *known == alias) {
                participants.push((alias, label));
            }
            continue;
        }
        if head_lower(line) == "title" {
            let text = word_and_tail(line).1.unwrap_or("").trim();
            title = (!text.is_empty()).then(|| text.to_owned());
            continue;
        }
        if is_sequence_control(line) {
            continue;
        }
        if let Some((from, to, text)) = parse_sequence_note(line) {
            messages.push(SeqMessage {
                from,
                to,
                text,
                dashed: true,
                note: true,
            });
            continue;
        }
        let Some((from, to, text, dashed)) = parse_sequence_arrow(line) else {
            return Err(flow_failure(number));
        };
        messages.push(SeqMessage {
            from,
            to,
            text,
            dashed,
            note: false,
        });
    }
    // Participant order: declarations first, then first appearance in a
    // message (upstream draws one lane per participant).
    for message in &messages {
        for name in [&message.from, &message.to] {
            if !participants.iter().any(|(known, _)| known == name) {
                participants.push((name.clone(), name.clone()));
            }
        }
    }
    Ok((title, participants, messages))
}

fn sequence_label<'a>(participants: &'a [(String, String)], alias: &'a str) -> &'a str {
    participants
        .iter()
        .find(|(known, _)| known == alias)
        .map(|(_, label)| label.as_str())
        .unwrap_or(alias)
}

fn compose_sequence(
    title: Option<&str>,
    participants: &[(String, String)],
    messages: &[SeqMessage],
    width: usize,
) -> Vec<String> {
    let width = width.max(1);
    let mut header = String::from("sequenceDiagram");
    if let Some(title) = title {
        header.push(' ');
        header.push_str(title);
    }
    let mut rows: Vec<String> = Vec::new();
    push_row(&mut rows, &header, width);
    let lanes: Vec<&str> = participants.iter().map(|(_, label)| label.as_str()).collect();
    push_row(&mut rows, &lanes.join(" · "), width);
    for message in messages {
        let from = sequence_label(participants, &message.from);
        let to = sequence_label(participants, &message.to);
        let line = if message.note {
            format!("note over {from}, {to}: {}", message.text)
        } else {
            let arrow = if message.dashed { "┄┄▶" } else { "──▶" };
            format!("{from} {arrow} {to}: {}", message.text)
        };
        push_row(&mut rows, &line, width);
    }
    if messages.is_empty() {
        push_row(&mut rows, "no messages", width);
    }
    rows
}

/// sequenceDiagram layout (`packages/mermaid/src/sequence/parser.ts`).
fn layout_sequence(request: &DiagramRequest<'_>) -> Result<Vec<String>, MermaidFailure> {
    let width = request.width.max(1);
    let (title, participants, messages) = parse_sequence(request.source)?;
    Ok(compose_sequence(
        title.as_deref(),
        &participants,
        &messages,
        width,
    ))
}

// ── stateDiagram ──────────────────────────────────────────────────────
//
// Grammar subset (`packages/mermaid/src/state/parser.ts`): `state X {`/`}`,
// `X : description`, `direction`/`classDef`/`note`/`style` directives and
// `A --> B` / `A --> B : label` transitions. `[*]` is the start/end marker.

fn state_node_label(id: &str) -> String {
    if id == "[*]" {
        "●".to_owned()
    } else {
        id.to_owned()
    }
}

fn parse_state(source: &str) -> Result<(Vec<FlowNode>, Vec<FlowEdge>), MermaidFailure> {
    let mut nodes: Vec<FlowNode> = Vec::new();
    let mut edges: Vec<FlowEdge> = Vec::new();
    let mut header_seen = false;
    for (index, raw) in source.split('\n').enumerate() {
        let number = index + 1;
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with("%%") || line == "}" {
            continue;
        }
        if !header_seen {
            if !is_state_header(line) {
                return Err(flow_failure(number));
            }
            header_seen = true;
            continue;
        }
        match head_lower(line).as_str() {
            "direction" | "classdef" | "class" | "click" | "note" | "style" | "hide"
            | "acctitle" | "accdescr" => continue,
            "state" => {
                let tail = word_and_tail(line).1.unwrap_or("").trim();
                let id = tail
                    .split(|ch: char| ch.is_whitespace() || ch == '{')
                    .find(|token| !token.is_empty())
                    .unwrap_or("");
                if id.is_empty() {
                    return Err(flow_failure(number));
                }
                flow_node_index(&mut nodes, id.to_owned(), state_node_label(id));
                continue;
            }
            _ => {}
        }
        if let Some((left, right)) = line.split_once("-->") {
            let (to, _label) = match right.split_once(':') {
                Some((to, label)) => (to.trim(), label.trim()),
                None => (right.trim(), ""),
            };
            let from = left.trim();
            if from.is_empty() || to.is_empty() {
                return Err(flow_failure(number));
            }
            let from_index = flow_node_index(&mut nodes, from.to_owned(), state_node_label(from));
            let to_index = flow_node_index(&mut nodes, to.to_owned(), state_node_label(to));
            if from_index != to_index {
                edges.push(FlowEdge {
                    from: from_index,
                    to: to_index,
                });
            }
            continue;
        }
        if let Some((id, description)) = line.split_once(':') {
            let id = id.trim();
            let description = description.trim();
            if id.is_empty() {
                return Err(flow_failure(number));
            }
            let label = if description.is_empty() {
                state_node_label(id)
            } else {
                description.to_owned()
            };
            flow_node_index(&mut nodes, id.to_owned(), label);
            continue;
        }
        return Err(flow_failure(number));
    }
    Ok((nodes, edges))
}

/// stateDiagram layout (`packages/mermaid/src/state/parser.ts`) reusing the
/// bounded flow rail geometry.
fn layout_state(request: &DiagramRequest<'_>) -> Result<Vec<String>, MermaidFailure> {
    let width = request.width.max(1);
    let (mut nodes, edges) = parse_state(request.source)?;
    if nodes.is_empty() {
        return Ok(Vec::new());
    }
    assign_flow_levels(&mut nodes, &edges);
    let mut rows = vec![clip_label("stateDiagram-v2", width)];
    rows.extend(compose_flow(&nodes, &edges, width));
    Ok(rows)
}

// ── gitGraph ──────────────────────────────────────────────────────────
//
// Grammar subset (`packages/mermaid/src/gitgraph/parser.ts`): `commit`,
// `branch <name>`, `checkout`/`switch <name>`, `merge <name>` and
// `cherry-pick`. Commit options (`id:`, `tag:`, `msg:`, `type:`) follow the
// command and are accepted without changing the lane count.

#[derive(Clone, Debug)]
struct GitBranch {
    name: String,
    commits: usize,
}

fn git_command(line: &str) -> (String, Option<String>) {
    let (head, tail) = word_and_tail(line);
    let head = head.to_ascii_lowercase();
    let name = tail.map(|tail| {
        tail.split(|ch: char| ch.is_whitespace() || ch == ':')
            .find(|token| !token.is_empty())
            .unwrap_or("")
            .to_owned()
    });
    (head, name)
}

fn parse_git_graph(source: &str) -> Result<(Option<String>, Vec<GitBranch>), MermaidFailure> {
    let mut title: Option<String> = None;
    let mut branches: Vec<GitBranch> = Vec::new();
    let mut current: Option<usize> = None;
    let mut header_seen = false;
    let mut statements = 0usize;
    let ensure_main = |branches: &mut Vec<GitBranch>, current: &mut Option<usize>| -> usize {
        if let Some(index) = branches.iter().position(|branch| branch.name == "main") {
            *current = Some(index);
            return index;
        }
        branches.push(GitBranch {
            name: "main".to_owned(),
            commits: 0,
        });
        *current = Some(branches.len() - 1);
        branches.len() - 1
    };
    for (index, raw) in source.split('\n').enumerate() {
        let number = index + 1;
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        if !header_seen {
            if !is_gitgraph_header(line) {
                return Err(flow_failure(number));
            }
            header_seen = true;
            continue;
        }
        let (command, argument) = git_command(line);
        match command.as_str() {
            "title" => {
                let text = word_and_tail(line).1.unwrap_or("").trim();
                title = (!text.is_empty()).then(|| text.to_owned());
            }
            "commit" => {
                statements += 1;
                let index = match current {
                    Some(index) => index,
                    None => ensure_main(&mut branches, &mut current),
                };
                branches[index].commits += 1;
            }
            "cherry-pick" => {
                statements += 1;
                let index = match current {
                    Some(index) => index,
                    None => ensure_main(&mut branches, &mut current),
                };
                branches[index].commits += 1;
            }
            "branch" => {
                statements += 1;
                let name = argument.unwrap_or_default();
                if name.is_empty() {
                    return Err(flow_failure(number));
                }
                if !branches.iter().any(|branch| branch.name == name) {
                    ensure_main(&mut branches, &mut current);
                    branches.push(GitBranch {
                        name: name.clone(),
                        commits: 0,
                    });
                }
                current = branches.iter().position(|branch| branch.name == name);
            }
            "checkout" | "switch" => {
                statements += 1;
                let name = argument.unwrap_or_default();
                if name.is_empty() {
                    return Err(flow_failure(number));
                }
                if !branches.iter().any(|branch| branch.name == name) {
                    branches.push(GitBranch {
                        name: name.clone(),
                        commits: 0,
                    });
                }
                current = branches.iter().position(|branch| branch.name == name);
            }
            "merge" => {
                statements += 1;
                let name = argument.unwrap_or_default();
                if name.is_empty() {
                    return Err(flow_failure(number));
                }
                if !branches.iter().any(|branch| branch.name == name) {
                    branches.push(GitBranch {
                        name: name.clone(),
                        commits: 0,
                    });
                }
                let index = match current {
                    Some(index) => index,
                    None => ensure_main(&mut branches, &mut current),
                };
                branches[index].commits += 1;
            }
            _ => {}
        }
    }
    if statements == 0 {
        return Ok((title, Vec::new()));
    }
    Ok((title, branches))
}

fn compose_git_graph(title: Option<&str>, branches: &[GitBranch], width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut header = String::from("gitGraph");
    if let Some(title) = title {
        header.push(' ');
        header.push_str(title);
    }
    let mut rows: Vec<String> = Vec::new();
    push_row(&mut rows, &header, width);
    push_row(&mut rows, "branch   commits", width);
    let name_width = branches
        .iter()
        .map(|branch| branch.name.chars().count())
        .max()
        .unwrap_or(1)
        .min(width.saturating_sub(2))
        .max(1);
    let lane_width = width.saturating_sub(name_width + 1).max(1);
    for branch in branches {
        let mut line = pad_right(&branch.name, name_width);
        line.push(' ');
        let mut lane: Vec<char> = Vec::new();
        let capacity = ((lane_width + 1) / 2).max(1);
        let shown = branch.commits.min(capacity);
        for commit in 0..shown {
            if commit > 0 {
                lane.push('─');
            }
            lane.push('●');
        }
        if branch.commits > shown {
            lane.push('+');
        }
        line.extend(lane);
        push_row(&mut rows, &line, width);
    }
    rows
}

/// gitGraph layout (`packages/mermaid/src/gitgraph/parser.ts`).
fn layout_git_graph(request: &DiagramRequest<'_>) -> Result<Vec<String>, MermaidFailure> {
    let width = request.width.max(1);
    let (title, branches) = parse_git_graph(request.source)?;
    Ok(compose_git_graph(title.as_deref(), &branches, width))
}

// ── timeline ──────────────────────────────────────────────────────────
//
// Grammar subset (`packages/mermaid/src/timeline/parser.ts`): `title`,
// `section` headings and `period : event [: event…]` entries.

#[derive(Clone, Debug)]
struct TimelineEntry {
    period: String,
    events: Vec<String>,
}

fn parse_timeline(source: &str) -> Result<(Option<String>, Vec<TimelineEntry>), MermaidFailure> {
    let mut title: Option<String> = None;
    let mut entries: Vec<TimelineEntry> = Vec::new();
    let mut header_seen = false;
    for (index, raw) in source.split('\n').enumerate() {
        let number = index + 1;
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        if !header_seen {
            if !is_timeline_header(line) {
                return Err(flow_failure(number));
            }
            header_seen = true;
            continue;
        }
        match head_lower(line).as_str() {
            "title" => {
                let text = word_and_tail(line).1.unwrap_or("").trim();
                title = (!text.is_empty()).then(|| text.to_owned());
            }
            "section" | "acctitle" | "accdescr" => {}
            _ => {
                let (period, rest) = match line.split_once(':') {
                    Some((period, rest)) => (period.trim(), rest),
                    None => (line, ""),
                };
                if period.is_empty() {
                    return Err(flow_failure(number));
                }
                let events = rest
                    .split(':')
                    .map(str::trim)
                    .filter(|event| !event.is_empty())
                    .map(str::to_owned)
                    .collect();
                entries.push(TimelineEntry {
                    period: period.to_owned(),
                    events,
                });
            }
        }
    }
    Ok((title, entries))
}

fn compose_timeline(
    title: Option<&str>,
    entries: &[TimelineEntry],
    width: usize,
) -> Vec<String> {
    let width = width.max(1);
    let mut header = String::from("timeline");
    if let Some(title) = title {
        header.push(' ');
        header.push_str(title);
    }
    let mut rows: Vec<String> = Vec::new();
    push_row(&mut rows, &header, width);
    push_row(&mut rows, &"─".repeat(width), width);
    if entries.is_empty() {
        push_row(&mut rows, "no entries", width);
        return rows;
    }
    for entry in entries {
        let line = if entry.events.is_empty() {
            entry.period.clone()
        } else {
            format!("{} ── {}", entry.period, entry.events.join(" · "))
        };
        push_row(&mut rows, &line, width);
    }
    rows
}

/// timeline layout (`packages/mermaid/src/timeline/parser.ts`).
fn layout_timeline(request: &DiagramRequest<'_>) -> Result<Vec<String>, MermaidFailure> {
    let width = request.width.max(1);
    let (title, entries) = parse_timeline(request.source)?;
    Ok(compose_timeline(title.as_deref(), &entries, width))
}

// ── Outcome ───────────────────────────────────────────────────────────

/// Rendered diagram footprint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagramFrame {
    pub kind: MermaidDiagramKind,
    /// Exact source this frame was produced from (prefix source for partial
    /// recovery, previous source for a retained frame).
    pub source: String,
    /// Canvas width in cells (`width: "100%"` is the viewport; the canvas may
    /// be wider and scroll horizontally, `markdown.ts:66-75`).
    pub width: usize,
    /// Canvas height in rows (`markdown.ts:71`).
    pub height: usize,
    /// Always [`DIAGRAM_MARGIN_TOP`] for diagrams (`markdown.ts:74`).
    pub margin_top: usize,
    /// True when the previous good frame for this block was reused
    /// (`markdown.ts:290-295`).
    pub retained: bool,
    /// True when the frame came from the `(source, width, theme)` cache.
    pub from_cache: bool,
}

impl DiagramFrame {
    /// Rows reserved in the transcript, including the diagram margin.
    #[must_use]
    pub fn footprint_rows(&self) -> usize {
        self.margin_top + self.height
    }

    /// Cells occupied by the canvas itself (margin excluded).
    #[must_use]
    pub fn canvas_cells(&self) -> usize {
        self.width.saturating_mul(self.height)
    }

    /// Footprint cells for a container of `container_width` columns: the
    /// renderable is `width: "100%"`, so the reserved width is the container
    /// width unless the canvas is wider (then it scrolls).
    #[must_use]
    pub fn footprint_cells(&self, container_width: usize) -> usize {
        container_width.max(self.width).saturating_mul(self.footprint_rows())
    }

    /// Viewport for drag/wheel scrolling (`markdown.ts:76-108`).
    #[must_use]
    pub fn viewport(&self, container_width: usize) -> DiagramViewport {
        DiagramViewport::new(self.width, container_width)
    }
}

/// Why the fence stays a plain code block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MermaidFallbackReason {
    /// `detectMermaidDiagram` returned `undefined` (`detect.ts:9-17`).
    UndetectedKind,
    /// Source exceeds [`MAX_MERMAID_SOURCE_BYTES`] (OC2 bound, fail-closed).
    SourceTooLarge { bytes: usize },
    /// Unsupported/invalid syntax at a 1-based line (`markdown.ts:298`).
    UnsupportedSyntax { line: usize },
    /// The canvas exceeds the upstream 250 000-cell limit (`canvas.ts:43,82`).
    OversizedCanvas { width: usize, height: usize },
    /// The painter produced a zero-height canvas (`markdown.ts:307`).
    EmptyCanvas,
    /// No painter configured.
    RendererUnavailable,
}

impl fmt::Display for MermaidFallbackReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UndetectedKind => f.write_str("not a supported Mermaid diagram"),
            Self::SourceTooLarge { bytes } => {
                write!(f, "Mermaid source of {bytes} bytes exceeds the limit")
            }
            Self::UnsupportedSyntax { line } => {
                write!(f, "unsupported Mermaid syntax at line {line}")
            }
            Self::OversizedCanvas { width, height } => {
                write!(f, "diagram canvas {width}x{height} exceeds the cell limit")
            }
            Self::EmptyCanvas => f.write_str("diagram produced an empty canvas"),
            Self::RendererUnavailable => f.write_str("no Mermaid renderer configured"),
        }
    }
}

/// Plain code-block fallback. The source is preserved verbatim; the block
/// paints one row per source line (`Markdown.ts:1171-1186`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MermaidFallback {
    pub reason: MermaidFallbackReason,
    pub source: String,
    pub code_rows: usize,
}

impl MermaidFallback {
    /// Rows the fallback code block occupies (no diagram margin).
    #[must_use]
    pub fn rows(&self) -> usize {
        self.code_rows
    }
}

/// Renderer decision for one fence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MermaidOutcome {
    Rendered(DiagramFrame),
    Fallback(MermaidFallback),
}

impl MermaidOutcome {
    #[must_use]
    pub fn frame(&self) -> Option<&DiagramFrame> {
        match self {
            Self::Rendered(frame) => Some(frame),
            Self::Fallback(_) => None,
        }
    }

    #[must_use]
    pub fn fallback(&self) -> Option<&MermaidFallback> {
        match self {
            Self::Rendered(_) => None,
            Self::Fallback(fallback) => Some(fallback),
        }
    }
}

// ── Render cache ──────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct CacheKey {
    source: String,
    width: usize,
    theme: String,
}

#[derive(Debug, Default)]
struct RenderCache {
    entries: BTreeMap<CacheKey, DiagramFrameSize>,
    order: VecDeque<CacheKey>,
}

impl RenderCache {
    fn get(&self, key: &CacheKey) -> Option<DiagramFrameSize> {
        self.entries.get(key).copied()
    }

    fn insert(&mut self, key: CacheKey, value: DiagramFrameSize) {
        if self.entries.insert(key.clone(), value).is_none() {
            self.order.push_back(key);
        }
        while self.entries.len() > MAX_CACHE_ENTRIES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

#[derive(Clone, Debug)]
struct LastGood {
    kind: MermaidDiagramKind,
    source: String,
    size: DiagramFrameSize,
}

// ── Renderer ──────────────────────────────────────────────────────────

/// Fence renderer. The lifecycle mirrors
/// `packages/merman/src/markdown.ts:268-336`: detect, bound, paint, recover
/// from a syntax error using the previous good frame of the same kind or a
/// non-blank prefix, and fall back to the plain code block otherwise.
#[derive(Debug)]
pub struct MermaidRenderer<P: DiagramPainter> {
    painter: P,
    theme: MermaidTheme,
    layout_max_width: usize,
    cache: RenderCache,
    last_good: BTreeMap<usize, LastGood>,
    last_good_order: Vec<usize>,
}

impl MermaidRenderer<NoDiagramPainter> {
    /// Fail-closed renderer: everything falls back to the code block.
    #[must_use]
    pub fn without_painter(theme: MermaidTheme) -> Self {
        Self::new(NoDiagramPainter, theme)
    }
}

impl<P: DiagramPainter> MermaidRenderer<P> {
    #[must_use]
    pub fn new(painter: P, theme: MermaidTheme) -> Self {
        Self {
            painter,
            theme,
            layout_max_width: DEFAULT_LAYOUT_MAX_WIDTH,
            cache: RenderCache::default(),
            last_good: BTreeMap::new(),
            last_good_order: Vec::new(),
        }
    }

    /// Replace the configured `layoutMaxWidth` (default 120,
    /// `markdown.ts:279-280`).
    #[must_use]
    pub fn with_layout_max_width(mut self, width: usize) -> Self {
        self.layout_max_width = width.max(1);
        self
    }

    #[must_use]
    pub fn theme(&self) -> &MermaidTheme {
        &self.theme
    }

    /// The configured painter. The live view reads glyph cells from it after
    /// a `Rendered` frame ([`CellDiagramPainter::cells`]).
    #[must_use]
    pub fn painter(&self) -> &P {
        &self.painter
    }

    /// Changing the theme changes the cache key; retained last-good frames are
    /// kept per block (upstream re-renders them with the new colors).
    pub fn set_theme(&mut self, theme: MermaidTheme) {
        self.theme = theme;
    }

    #[must_use]
    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }

    #[must_use]
    pub fn last_good_kind(&self, block_id: usize) -> Option<MermaidDiagramKind> {
        self.last_good.get(&block_id).map(|entry| entry.kind)
    }

    /// Drop retained state for a block whose renderable was destroyed
    /// (`markdown.ts:330-335`; the caller invokes this during reconciliation).
    pub fn forget_block(&mut self, block_id: usize) {
        if self.last_good.remove(&block_id).is_some() {
            self.last_good_order.retain(|id| *id != block_id);
        }
    }

    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }

    /// Effective layout width: `min(layoutMaxWidth, max(1, terminal))`
    /// (`markdown.ts:279-281`).
    #[must_use]
    pub fn effective_width(&self, terminal_width: usize) -> usize {
        self.layout_max_width.min(terminal_width.max(1))
    }

    /// Resolve one fence. Deterministic and side-effect free apart from the
    /// bounded caches.
    pub fn render(&mut self, fence: &MermaidFence, terminal_width: usize) -> MermaidOutcome {
        let fallback = |reason: MermaidFallbackReason| {
            MermaidOutcome::Fallback(MermaidFallback {
                reason,
                source: fence.source.clone(),
                code_rows: fence.source.split('\n').count(),
            })
        };

        if fence.truncated {
            // OC2 bound: never hand an unbounded document to a parser.
            return fallback(MermaidFallbackReason::SourceTooLarge {
                bytes: fence.total_bytes,
            });
        }
        let Some(kind) = detect_kind(&fence.source) else {
            return fallback(MermaidFallbackReason::UndetectedKind);
        };
        let width = self.effective_width(terminal_width);
        let key = CacheKey {
            source: fence.source.clone(),
            width,
            theme: self.theme.id(),
        };
        if let Some(size) = self.cache.get(&key) {
            self.claim(fence.block_id, kind, fence.source.clone(), size);
            return MermaidOutcome::Rendered(DiagramFrame {
                kind,
                source: fence.source.clone(),
                width: size.width,
                height: size.height,
                margin_top: DIAGRAM_MARGIN_TOP,
                retained: false,
                from_cache: true,
            });
        }

        let painted = {
            let request = DiagramRequest {
                kind,
                source: &fence.source,
                width,
                theme: &self.theme,
            };
            self.painter.paint(&request)
        };

        match painted {
            Ok(size) => match validate_size(size) {
                Ok(size) => {
                    self.store(key, fence.block_id, kind, &fence.source, size);
                    MermaidOutcome::Rendered(DiagramFrame {
                        kind,
                        source: fence.source.clone(),
                        width: size.width,
                        height: size.height,
                        margin_top: DIAGRAM_MARGIN_TOP,
                        retained: false,
                        from_cache: false,
                    })
                }
                Err(reason) => fallback(reason),
            },
            Err(MermaidFailure::UnsupportedSyntax { line }) => {
                self.recover_from_syntax(fence, kind, width, line)
            }
            Err(MermaidFailure::CanvasTooLarge { width, height }) => {
                fallback(MermaidFallbackReason::OversizedCanvas { width, height })
            }
            Err(MermaidFailure::Unavailable) => {
                fallback(MermaidFallbackReason::RendererUnavailable)
            }
        }
    }

    /// `markdown.ts:289-315`.
    fn recover_from_syntax(
        &mut self,
        fence: &MermaidFence,
        kind: MermaidDiagramKind,
        width: usize,
        line: usize,
    ) -> MermaidOutcome {
        let fallback = || {
            MermaidOutcome::Fallback(MermaidFallback {
                reason: MermaidFallbackReason::UnsupportedSyntax { line },
                source: fence.source.clone(),
                code_rows: fence.source.split('\n').count(),
            })
        };

        if let Some(previous) = self.last_good.get(&fence.block_id) {
            if previous.kind == kind {
                let frame = DiagramFrame {
                    kind,
                    source: previous.source.clone(),
                    width: previous.size.width,
                    height: previous.size.height,
                    margin_top: DIAGRAM_MARGIN_TOP,
                    retained: true,
                    from_cache: false,
                };
                let (source, size) = (previous.source.clone(), previous.size);
                self.claim(fence.block_id, kind, source, size);
                return MermaidOutcome::Rendered(frame);
            }
        }

        let lines: Vec<&str> = fence.source.split('\n').collect();
        let trailing_content = lines
            .iter()
            .skip(line)
            .any(|candidate| !candidate.trim().is_empty());
        if line <= 2 || trailing_content {
            return fallback();
        }
        let end = line.saturating_sub(1).min(lines.len());
        let prefix = lines[..end].join("\n");
        if prefix.is_empty() {
            return fallback();
        }

        let painted = {
            let request = DiagramRequest {
                kind,
                source: &prefix,
                width,
                theme: &self.theme,
            };
            self.painter.paint(&request)
        };
        match painted {
            Ok(size) => match validate_size(size) {
                Ok(size) if size.height > 0 => {
                    let key = CacheKey {
                        source: prefix.clone(),
                        width,
                        theme: self.theme.id(),
                    };
                    self.store(key, fence.block_id, kind, &prefix, size);
                    MermaidOutcome::Rendered(DiagramFrame {
                        kind,
                        source: prefix,
                        width: size.width,
                        height: size.height,
                        margin_top: DIAGRAM_MARGIN_TOP,
                        retained: false,
                        from_cache: false,
                    })
                }
                _ => fallback(),
            },
            Err(MermaidFailure::CanvasTooLarge { width, height }) => {
                MermaidOutcome::Fallback(MermaidFallback {
                    reason: MermaidFallbackReason::OversizedCanvas { width, height },
                    source: fence.source.clone(),
                    code_rows: fence.source.split('\n').count(),
                })
            }
            Err(_) => fallback(),
        }
    }

    fn store(
        &mut self,
        key: CacheKey,
        block_id: usize,
        kind: MermaidDiagramKind,
        source: &str,
        size: DiagramFrameSize,
    ) {
        self.cache.insert(key, size);
        self.claim(block_id, kind, source.to_owned(), size);
    }

    /// `claimLastGood` (`markdown.ts:322-336`), bounded per block.
    fn claim(&mut self, block_id: usize, kind: MermaidDiagramKind, source: String, size: DiagramFrameSize) {
        if !self.last_good.contains_key(&block_id) {
            self.last_good_order.push(block_id);
            while self.last_good_order.len() > MAX_LAST_GOOD_BLOCKS {
                let oldest = self.last_good_order.remove(0);
                self.last_good.remove(&oldest);
            }
        }
        self.last_good.insert(
            block_id,
            LastGood {
                kind,
                source,
                size,
            },
        );
    }
}

fn validate_size(size: DiagramFrameSize) -> Result<DiagramFrameSize, MermaidFallbackReason> {
    if size.height == 0 {
        // `markdown.ts:307` refuses a zero-height diagram.
        return Err(MermaidFallbackReason::EmptyCanvas);
    }
    if size.width.saturating_mul(size.height) > MAX_DIAGRAM_CELLS {
        // `core/canvas.ts:82`
        return Err(MermaidFallbackReason::OversizedCanvas {
            width: size.width,
            height: size.height,
        });
    }
    Ok(size)
}

// ── Per-block renderer ownership (MD-008) ─────────────────────────────

/// Maximum block-scoped renderers retained at once (OC2 bound). Upstream
/// keeps one `lastGood` entry per live Markdown block; this bound only
/// caps the renderer objects, not correctness.
pub const MAX_BLOCK_RENDERERS: usize = 32;

#[derive(Debug)]
struct BlockRenderer<P: DiagramPainter> {
    renderer: MermaidRenderer<P>,
    viewport: Option<DiagramViewport>,
    /// Terminal width of the last render, so glyph cells can be re-requested
    /// without the caller re-supplying the width.
    last_terminal_width: usize,
}

/// One [`MermaidRenderer`] **per Markdown block id**, retained across frames.
///
/// Upstream `lastGood` (`packages/merman/src/markdown.ts:268-277,322-336`) is
/// keyed by the stable block id and lives as long as the renderable. The live
/// transcript repaints every block on every frame, so the renderer (and its
/// render cache + retained frame + horizontal drag offset) must be owned
/// outside a single paint call. `MermaidBlockRenderers` is that owner: call
/// [`render`](Self::render) with the block's fence on each frame and keep the
/// returned [`DiagramFrame`] for the row footprint.
#[derive(Debug)]
pub struct MermaidBlockRenderers<P: DiagramPainter> {
    painter: P,
    theme: MermaidTheme,
    layout_max_width: usize,
    blocks: BTreeMap<usize, BlockRenderer<P>>,
    order: Vec<usize>,
}

impl MermaidBlockRenderers<CellDiagramPainter> {
    /// The live OC2 configuration: [`CellDiagramPainter`] with the native
    /// theme, matching the values the live fence path uses.
    #[must_use]
    pub fn live() -> Self {
        Self::new(CellDiagramPainter, MermaidTheme::dark("oc2-native"))
    }

    /// Glyph rows for a rendered frame, using the block renderer's effective
    /// layout width. The caller paints them after the one-row `marginTop`
    /// (`markdown.ts:66-75`).
    #[must_use]
    pub fn cells(&self, block_id: usize, frame: &DiagramFrame) -> Option<Vec<String>> {
        let block = self.blocks.get(&block_id)?;
        let request = DiagramRequest {
            kind: frame.kind,
            source: &frame.source,
            width: block.renderer.effective_width(block.last_terminal_width),
            theme: &self.theme,
        };
        block.renderer.painter().cells(&request)
    }
}

impl<P: DiagramPainter + Clone> MermaidBlockRenderers<P> {
    #[must_use]
    pub fn new(painter: P, theme: MermaidTheme) -> Self {
        Self {
            painter,
            theme,
            layout_max_width: DEFAULT_LAYOUT_MAX_WIDTH,
            blocks: BTreeMap::new(),
            order: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_layout_max_width(mut self, width: usize) -> Self {
        self.layout_max_width = width.max(1);
        self
    }

    #[must_use]
    pub fn theme(&self) -> &MermaidTheme {
        &self.theme
    }

    /// Re-theme every retained block renderer (their caches re-key by theme).
    pub fn set_theme(&mut self, theme: MermaidTheme) {
        self.theme = theme.clone();
        for block in self.blocks.values_mut() {
            block.renderer.set_theme(theme.clone());
        }
    }

    #[must_use]
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    fn ensure_block(&mut self, block_id: usize) -> &mut BlockRenderer<P> {
        if !self.blocks.contains_key(&block_id) {
            self.order.push(block_id);
            while self.order.len() > MAX_BLOCK_RENDERERS {
                let oldest = self.order.remove(0);
                self.blocks.remove(&oldest);
            }
            let renderer = MermaidRenderer::new(self.painter.clone(), self.theme.clone())
                .with_layout_max_width(self.layout_max_width);
            self.blocks.insert(
                block_id,
                BlockRenderer {
                    renderer,
                    viewport: None,
                    last_terminal_width: 1,
                },
            );
        }
        self.blocks.get_mut(&block_id).expect("inserted block renderer")
    }

    /// Render one fence through its block's retained renderer. Cache hits,
    /// retained streaming frames and the error-recovery path therefore
    /// survive across frames.
    pub fn render(&mut self, fence: &MermaidFence, terminal_width: usize) -> MermaidOutcome {
        let block_id = fence.block_id;
        let block = self.ensure_block(block_id);
        block.last_terminal_width = terminal_width.max(1);
        let outcome = block.renderer.render(fence, terminal_width);
        if let MermaidOutcome::Rendered(frame) = &outcome {
            match block.viewport.as_mut() {
                Some(viewport) => viewport.resize(frame.width, terminal_width.max(1)),
                None => {
                    let mut viewport = DiagramViewport::new(frame.width, terminal_width.max(1));
                    viewport.resize(frame.width, terminal_width.max(1));
                    block.viewport = Some(viewport);
                }
            }
        }
        outcome
    }

    #[must_use]
    pub fn painter(&self, block_id: usize) -> Option<&P> {
        self.blocks.get(&block_id).map(|block| block.renderer.painter())
    }

    #[must_use]
    pub fn last_good_kind(&self, block_id: usize) -> Option<MermaidDiagramKind> {
        self.blocks.get(&block_id)?.renderer.last_good_kind(block_id)
    }

    #[must_use]
    pub fn cache_len(&self, block_id: usize) -> usize {
        self.blocks
            .get(&block_id)
            .map_or(0, |block| block.renderer.cache_len())
    }

    #[must_use]
    pub fn scroll_x(&self, block_id: usize) -> usize {
        self.blocks
            .get(&block_id)
            .and_then(|block| block.viewport.as_ref())
            .map_or(0, DiagramViewport::scroll_x)
    }

    #[must_use]
    pub fn viewport(&self, block_id: usize) -> Option<&DiagramViewport> {
        self.blocks.get(&block_id)?.viewport.as_ref()
    }

    /// `onMouseDown` at the block's retained viewport.
    pub fn mouse_down(&mut self, block_id: usize, button: MouseButton, x: usize) -> MouseEventOutcome {
        match self.blocks.get_mut(&block_id).and_then(|block| block.viewport.as_mut()) {
            Some(viewport) => viewport.mouse_down(button, x),
            None => MouseEventOutcome::PASSTHROUGH,
        }
    }

    /// `onMouseDrag` at the block's retained viewport (`scrollX -= dx`).
    pub fn mouse_drag(&mut self, block_id: usize, x: usize) -> bool {
        self.blocks
            .get_mut(&block_id)
            .and_then(|block| block.viewport.as_mut())
            .is_some_and(|viewport| viewport.mouse_drag(x))
    }

    pub fn mouse_drag_end(&mut self, block_id: usize) -> bool {
        self.blocks
            .get_mut(&block_id)
            .and_then(|block| block.viewport.as_mut())
            .is_some_and(DiagramViewport::mouse_drag_end)
    }

    /// `onMouseUp` (`markdown.ts:97-102`): a left-button release ends the
    /// drag; any other button is ignored. Kept on the block's retained
    /// viewport so the scroll offset established by the drag survives.
    pub fn mouse_up(&mut self, block_id: usize, button: MouseButton) -> bool {
        self.blocks
            .get_mut(&block_id)
            .and_then(|block| block.viewport.as_mut())
            .is_some_and(|viewport| viewport.mouse_up(button))
    }

    /// `onMouseScroll`: only horizontal wheel events are consumed.
    pub fn mouse_scroll(&mut self, block_id: usize, direction: ScrollDirection) -> bool {
        self.blocks
            .get_mut(&block_id)
            .and_then(|block| block.viewport.as_mut())
            .is_some_and(|viewport| viewport.mouse_scroll(direction))
    }

    /// Drop a destroyed block's renderer (`markdown.ts:330-335`).
    pub fn forget_block(&mut self, block_id: usize) {
        self.blocks.remove(&block_id);
        self.order.retain(|id| *id != block_id);
    }
}

// ── Horizontal viewport ───────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

/// Result of a mouse event on the diagram renderable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseEventOutcome {
    /// Event was handled (`preventDefault`/`stopPropagation` upstream).
    pub consumed: bool,
    /// Left-button mouse-down clears the selection (`markdown.ts:78-79`).
    pub clear_selection: bool,
}

impl MouseEventOutcome {
    const PASSTHROUGH: Self = Self {
        consumed: false,
        clear_selection: false,
    };
    const CONSUMED: Self = Self {
        consumed: true,
        clear_selection: false,
    };
}

/// Horizontal-only viewport for a rendered diagram
/// (`packages/merman/src/markdown.ts:76-108`). Vertical wheel events are never
/// consumed, so the transcript keeps scrolling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagramViewport {
    content_width: usize,
    viewport_width: usize,
    scroll_x: usize,
    drag_x: Option<usize>,
}

impl DiagramViewport {
    #[must_use]
    pub fn new(content_width: usize, viewport_width: usize) -> Self {
        Self {
            content_width,
            viewport_width,
            scroll_x: 0,
            drag_x: None,
        }
    }

    #[must_use]
    pub fn scroll_x(&self) -> usize {
        self.scroll_x
    }

    /// Largest scroll offset; the canvas is clamped to its content
    /// (OC2 bound, see module docs).
    #[must_use]
    pub fn max_scroll_x(&self) -> usize {
        self.content_width.saturating_sub(self.viewport_width)
    }

    /// Refit the viewport to a new canvas/container size while retaining the
    /// horizontal offset (a re-rendered frame must not snap the diagram back
    /// to column 0).
    pub fn resize(&mut self, content_width: usize, viewport_width: usize) {
        self.content_width = content_width;
        self.viewport_width = viewport_width.max(1);
        self.scroll_x = self.scroll_x.min(self.max_scroll_x());
    }

    #[must_use]
    pub fn viewport_width(&self) -> usize {
        self.viewport_width
    }

    /// `onMouseDown` (`markdown.ts:77-83`): only the left button is handled.
    pub fn mouse_down(&mut self, button: MouseButton, x: usize) -> MouseEventOutcome {
        if button != MouseButton::Left {
            return MouseEventOutcome::PASSTHROUGH;
        }
        self.drag_x = Some(x);
        MouseEventOutcome {
            consumed: true,
            clear_selection: true,
        }
    }

    /// `onMouseDrag` (`markdown.ts:84-91`): `scrollX -= dx`.
    pub fn mouse_drag(&mut self, x: usize) -> bool {
        let Some(previous) = self.drag_x else {
            return true;
        };
        self.drag_x = Some(x);
        if x >= previous {
            self.scroll_x = self.scroll_x.saturating_sub(x - previous);
        } else {
            self.scroll_x = (self.scroll_x + (previous - x)).min(self.max_scroll_x());
        }
        true
    }

    /// `onMouseDragEnd` (`markdown.ts:92-96`).
    pub fn mouse_drag_end(&mut self) -> bool {
        self.drag_x = None;
        true
    }

    /// `onMouseUp` (`markdown.ts:97-102`).
    pub fn mouse_up(&mut self, button: MouseButton) -> bool {
        if button != MouseButton::Left {
            return false;
        }
        self.drag_x = None;
        true
    }

    /// `onMouseScroll` (`markdown.ts:103-108`): only left/right are consumed.
    pub fn mouse_scroll(&mut self, direction: ScrollDirection) -> bool {
        matches!(direction, ScrollDirection::Left | ScrollDirection::Right)
    }
}

// ── Tests ─────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Clone)]
    struct StubPainter {
        responses: RefCell<Vec<Result<DiagramFrameSize, MermaidFailure>>>,
        calls: RefCell<Vec<(MermaidDiagramKind, String, usize)>>,
        default: DiagramFrameSize,
    }

    impl StubPainter {
        fn new(responses: Vec<Result<DiagramFrameSize, MermaidFailure>>) -> Self {
            Self {
                responses: RefCell::new(responses),
                calls: RefCell::new(Vec::new()),
                default: DiagramFrameSize::new(20, 4),
            }
        }

        fn call_count(&self) -> usize {
            self.calls.borrow().len()
        }

        fn sources(&self) -> Vec<String> {
            self.calls
                .borrow()
                .iter()
                .map(|(_, source, _)| source.clone())
                .collect()
        }
    }

    impl DiagramPainter for StubPainter {
        fn paint(&self, request: &DiagramRequest<'_>) -> Result<DiagramFrameSize, MermaidFailure> {
            self.calls.borrow_mut().push((
                request.kind,
                request.source.to_owned(),
                request.width,
            ));
            let mut responses = self.responses.borrow_mut();
            if responses.is_empty() {
                return Ok(self.default);
            }
            responses.remove(0)
        }
    }

    fn fence(language: &str, source: &str, block_id: usize) -> MermaidFence {
        MermaidFence::from_code_block(Some(language), source, block_id).expect("mermaid fence")
    }

    fn renderer(painter: StubPainter) -> MermaidRenderer<StubPainter> {
        MermaidRenderer::new(painter, MermaidTheme::dark("opencode"))
    }

    /// MD-008. Upstream: `packages/merman/src/detect.ts:9-16` and the header
    /// matchers in `flowchart|gantt|gitgraph|sequence|state|timeline` parsers.
    #[test]
    fn md_008_each_supported_mermaid_kind_is_detected() {
        let cases = [
            ("graph TD\nA-->B", MermaidDiagramKind::Flowchart),
            ("flowchart LR\nA-->B", MermaidDiagramKind::Flowchart),
            ("%% comment\n\ngantt\ntitle x", MermaidDiagramKind::Gantt),
            ("gitGraph LR:\ncommit", MermaidDiagramKind::GitGraph),
            ("gitGraph:\ncommit", MermaidDiagramKind::GitGraph),
            ("sequenceDiagram\nA->>B: hi", MermaidDiagramKind::Sequence),
            ("stateDiagram-v2\n[*] --> S", MermaidDiagramKind::State),
            ("timeline TD\ntitle x", MermaidDiagramKind::Timeline),
        ];
        for (source, expected) in cases {
            assert_eq!(detect_kind(source), Some(expected), "{source:?}");
            assert_eq!(expected.as_str(), expected.as_str());
        }
        assert_eq!(MermaidDiagramKind::GitGraph.as_str(), "gitGraph");
        // Unknown kinds are not Mermaid diagrams here (`detect.ts:16`).
        for source in ["pie\n\"a\": 1", "classDiagram\nA <|-- B", "erDiagram\nA ||--o{ B", "", "  \n%% only\n"] {
            assert_eq!(detect_kind(source), None, "{source:?}");
        }
        // A direction suffix outside the accepted set is not a header.
        assert_eq!(detect_kind("graph XY\nA-->B"), None);
        assert_eq!(detect_kind("timeline BT\nx"), None);
        assert_eq!(detect_kind("gitGraph XX\ncommit"), None);
    }

    #[test]
    fn md_008_all_detected_kinds_replace_the_fence_with_diagram_rows() {
        let painter = CellDiagramPainter;
        let theme = MermaidTheme::default();
        for source in [
            "gantt\ntitle release",
            "gitGraph\ncommit",
            "sequenceDiagram\nA->>B: hello",
            "stateDiagram-v2\n[*] --> Ready",
            "timeline\n2024 : release",
        ] {
            let kind = detect_kind(source).expect("supported kind");
            let request = DiagramRequest {
                kind,
                source,
                width: 40,
                theme: &theme,
            };
            let rows = painter.cells(&request).expect("diagram rows");
            assert!(rows.len() >= 3, "{kind:?}: {rows:?}");
            assert!(rows.iter().all(|row| row.chars().count() <= 40));
            assert!(rows.iter().any(|row| row.contains(kind.as_str())));
        }
    }

    /// MD-008. The live `MermaidRenderer::render` path sizes a block from
    /// `DiagramPainter::paint`, not from `cells`. Every non-flow layout must
    /// therefore report a non-empty, canvas-bounded frame size (the same
    /// `width: "100%"` bound a flowchart respects) so the rendered frame can
    /// replace its fence instead of falling back to a text card.
    #[test]
    fn md_008_non_flow_layouts_paint_bounded_frame_sizes() {
        let theme = MermaidTheme::default();
        for source in [
            "gantt\ntitle x\nbuild :done, 2d",
            "gitGraph\ncommit\nbranch dev\ncommit",
            "sequenceDiagram\nA->>B: hi",
            "stateDiagram-v2\n[*] --> S\nS --> [*]",
            "timeline\n2024 : release",
        ] {
            let kind = detect_kind(source).expect("supported kind");
            let request = DiagramRequest {
                kind,
                source,
                width: 40,
                theme: &theme,
            };
            let size = CellDiagramPainter.paint(&request).expect("frame size");
            assert!(size.height > 0, "{kind}: {size:?}");
            assert!((1..=40).contains(&size.width), "{kind}: {size:?}");
        }
    }

    /// MD-008. Upstream: `packages/merman/src/markdown.ts:66-75` (width 100%,
    /// fixed height, marginTop 1) and `76-108` (drag/wheel handling).
    #[test]
    fn md_008_wide_diagram_drag_scrolls_and_clamps() {
        let frame = DiagramFrame {
            kind: MermaidDiagramKind::Flowchart,
            source: "graph TD\nA-->B".to_owned(),
            width: 200,
            height: 12,
            margin_top: DIAGRAM_MARGIN_TOP,
            retained: false,
            from_cache: false,
        };
        assert_eq!(frame.footprint_rows(), 13);
        assert_eq!(frame.canvas_cells(), 2400);
        assert_eq!(frame.footprint_cells(80), 200 * 13);

        let mut viewport = frame.viewport(80);
        assert_eq!(viewport.max_scroll_x(), 120);
        assert_eq!(viewport.scroll_x(), 0);

        let down = viewport.mouse_down(MouseButton::Left, 100);
        assert!(down.consumed);
        assert!(down.clear_selection);
        assert!(viewport.mouse_drag(60)); // drag left by 40 -> scroll right by 40
        assert_eq!(viewport.scroll_x(), 40);
        assert!(viewport.mouse_drag(0)); // drag further left by 60 -> 100
        assert_eq!(viewport.scroll_x(), 100);
        assert!(viewport.mouse_drag(10)); // drag right by 10
        assert_eq!(viewport.scroll_x(), 90);
        assert!(viewport.mouse_drag_end());
        assert!(viewport.mouse_drag(200)); // no drag in progress: consumed, no move
        assert_eq!(viewport.scroll_x(), 90);
        assert!(viewport.mouse_up(MouseButton::Left));

        // Right button is ignored; vertical wheel reaches the transcript.
        assert_eq!(
            viewport.mouse_down(MouseButton::Other, 10),
            MouseEventOutcome::PASSTHROUGH
        );
        assert!(!viewport.mouse_up(MouseButton::Other));
        assert!(viewport.mouse_scroll(ScrollDirection::Left));
        assert!(viewport.mouse_scroll(ScrollDirection::Right));
        assert!(!viewport.mouse_scroll(ScrollDirection::Up));
        assert!(!viewport.mouse_scroll(ScrollDirection::Down));
    }

    /// MD-008. A re-laid-out frame refits the retained viewport without
    /// snapping it back to column 0; the offset is only clamped to the new
    /// content bound. This is the `DiagramViewport::resize` path taken by
    /// `MermaidBlockRenderers::render` on every later frame.
    #[test]
    fn md_008_viewport_resize_retains_scroll_within_bounds() {
        let mut viewport = DiagramViewport::new(200, 80);
        assert!(viewport.mouse_down(MouseButton::Left, 100).consumed);
        assert!(viewport.mouse_drag(10)); // scrollX += 90
        assert_eq!(viewport.scroll_x(), 90);

        viewport.resize(200, 80); // same geometry: offset kept
        assert_eq!(viewport.scroll_x(), 90);
        viewport.resize(500, 80); // wider canvas: offset kept
        assert_eq!(viewport.scroll_x(), 90);
        viewport.resize(100, 80); // narrower canvas: clamped to max 20
        assert_eq!(viewport.max_scroll_x(), 20);
        assert_eq!(viewport.scroll_x(), 20);
        assert_eq!(viewport.viewport_width(), 80);
    }

    /// MD-008. Upstream: `packages/merman/src/markdown.ts:97-102` – the
    /// per-block owner forwards a mouse-up to the retained viewport, so a
    /// wide diagram's drag ends without losing the horizontal offset. A
    /// non-left release is ignored, and a drag after the release is consumed
    /// but never moves the offset.
    #[test]
    fn md_008_block_renderer_mouse_up_ends_drag() {
        let painter = StubPainter::new(vec![Ok(DiagramFrameSize::new(200, 6))]);
        let mut blocks = MermaidBlockRenderers::new(painter, MermaidTheme::dark("opencode"));
        let outcome = blocks.render(&fence("mermaid", "graph TD\nA-->B", 12), 80);
        assert!(outcome.frame().is_some());
        assert_eq!(blocks.viewport(12).expect("viewport").max_scroll_x(), 120);

        assert!(blocks.mouse_down(12, MouseButton::Left, 100).clear_selection);
        assert!(blocks.mouse_drag(12, 60)); // drag left 40 -> scrollX 40
        assert_eq!(blocks.scroll_x(12), 40);

        // A non-left release does not end the drag (`markdown.ts:99-101`).
        assert!(!blocks.mouse_up(12, MouseButton::Other));
        assert!(blocks.mouse_drag(12, 20)); // still dragging -> scrollX 80
        assert_eq!(blocks.scroll_x(12), 80);

        // The left release ends the drag; the offset is retained.
        assert!(blocks.mouse_up(12, MouseButton::Left));
        assert_eq!(blocks.scroll_x(12), 80);
        assert!(blocks.mouse_drag(12, 0)); // no drag in progress: consumed, no move
        assert_eq!(blocks.scroll_x(12), 80);

        // Unknown blocks pass through without a viewport.
        assert!(!blocks.mouse_up(99, MouseButton::Left));
        assert_eq!(blocks.mouse_down(99, MouseButton::Left, 5), MouseEventOutcome::PASSTHROUGH);
    }

    /// MD-008. Upstream: `packages/merman/src/markdown.ts:289-315` – a syntax
    /// error keeps the previous good frame of the same kind, otherwise a
    /// prefix is retried when every line after the error line is blank.
    #[test]
    fn md_008_streaming_partial_syntax_retains_prefix() {
        let source = "graph TD\nA-->B\nC-->D\nBOGUS\n";
        let painter = StubPainter::new(vec![
            Err(MermaidFailure::UnsupportedSyntax { line: 4 }),
            Ok(DiagramFrameSize::new(30, 10)),
            Err(MermaidFailure::UnsupportedSyntax { line: 3 }),
        ]);
        let mut renderer = renderer(painter);

        let first = renderer.render(&fence("mermaid", source, 7), 100);
        let frame = first.frame().expect("prefix diagram");
        assert_eq!(frame.source, "graph TD\nA-->B\nC-->D");
        assert_eq!(frame.height, 10);
        assert_eq!(frame.footprint_rows(), 11);
        assert!(!frame.retained);
        assert_eq!(renderer.last_good_kind(7), Some(MermaidDiagramKind::Flowchart));

        // Next streaming update errors again; the previous frame is retained
        // even though the error is on line 3 (previous check runs first).
        let second = renderer.render(&fence("mermaid", "graph TD\nA-->B\n??\n", 7), 100);
        let retained = second.frame().expect("retained diagram");
        assert!(retained.retained);
        assert_eq!(retained.source, "graph TD\nA-->B\nC-->D");
        assert_eq!(retained.height, 10);
        assert_eq!(retained.kind, MermaidDiagramKind::Flowchart);
    }

    /// MD-008. Upstream: `packages/merman/src/markdown.ts:298,312,316` – a
    /// syntax error on line <= 2, or with non-blank trailing lines, leaves the
    /// plain code block; the exact source is preserved.
    #[test]
    fn md_008_invalid_syntax_falls_back_to_plain_code() {
        let painter = StubPainter::new(vec![
            Err(MermaidFailure::UnsupportedSyntax { line: 2 }),
            Err(MermaidFailure::UnsupportedSyntax { line: 3 }),
        ]);
        let mut renderer = renderer(painter);

        let source = "graph TD\n???\nA-->B";
        let outcome = renderer.render(&fence("mermaid", source, 1), 80);
        let fallback = outcome.fallback().expect("line <= 2 fallback");
        assert_eq!(
            fallback.reason,
            MermaidFallbackReason::UnsupportedSyntax { line: 2 }
        );
        assert_eq!(fallback.source, source);
        assert_eq!(fallback.rows(), 3); // one row per source line, no margin

        // Error on line 3 but a non-blank line follows it -> fallback.
        let trailing = "graph TD\nA-->B\n???\nstill here";
        let outcome = renderer.render(&fence("mermaid", trailing, 1), 80);
        let fallback = outcome.fallback().expect("trailing content fallback");
        assert_eq!(
            fallback.reason,
            MermaidFallbackReason::UnsupportedSyntax { line: 3 }
        );
        assert_eq!(fallback.source, trailing);
        assert_eq!(fallback.rows(), 4);
    }

    /// MD-008. Upstream: `packages/merman/src/core/canvas.ts:43-56,79-82`
    /// (250 000-cell limit) and `markdown.ts:316-318` (size error falls back).
    #[test]
    fn md_008_oversized_canvas_and_input_fall_back() {
        let painter = StubPainter::new(vec![
            Err(MermaidFailure::CanvasTooLarge {
                width: 1000,
                height: 400,
            }),
            Ok(DiagramFrameSize::new(500_000, 1)),
            Ok(DiagramFrameSize::new(10, 4)), // must not be reached
        ]);
        let mut renderer = renderer(painter);

        let outcome = renderer.render(&fence("mermaid", "graph TD\nA-->B", 1), 80);
        assert_eq!(
            outcome.fallback().map(|fallback| fallback.reason),
            Some(MermaidFallbackReason::OversizedCanvas {
                width: 1000,
                height: 400
            })
        );

        // A painter that ignores the limit is still rejected by validation.
        let outcome = renderer.render(&fence("mermaid", "graph TD\nA-->B", 2), 80);
        assert_eq!(
            outcome.fallback().map(|fallback| fallback.reason),
            Some(MermaidFallbackReason::OversizedCanvas {
                width: 500_000,
                height: 1
            })
        );

        // Bounded input: an oversized fence is never handed to the painter.
        let huge = format!("graph TD\n{}", "A-->B\n".repeat(20_000));
        assert!(huge.len() > MAX_MERMAID_SOURCE_BYTES);
        let fence = fence("mermaid", &huge, 3);
        assert!(fence.truncated);
        let outcome = renderer.render(&fence, 80);
        assert_eq!(
            outcome.fallback().map(|fallback| fallback.reason),
            Some(MermaidFallbackReason::SourceTooLarge {
                bytes: huge.len()
            })
        );
    }

    /// MD-008. Fence/language recognition is case-insensitive and only the
    /// `mermaid` language key is registered upstream
    /// (`packages/merman/src/plugin.ts:8-13`); content is `token.text`
    /// (`Markdown.ts:1171-1186`).
    #[test]
    fn md_008_fence_info_and_language_recognition() {
        let info = parse_fence_info("```mermaid title=flow\n").expect("fence");
        assert_eq!(info.marker, '`');
        assert_eq!(info.marker_len, 3);
        assert_eq!(info.language.as_deref(), Some("mermaid"));
        assert_eq!(info.info, "mermaid title=flow");

        let tilde = parse_fence_info("   ~~~MERMAID\n").expect("tilde fence");
        assert_eq!(tilde.marker, '~');
        assert_eq!(tilde.marker_len, 3);
        assert_eq!(tilde.language.as_deref(), Some("mermaid"));

        assert!(parse_fence_info("    ```mermaid\n").is_none()); // 4 spaces
        assert!(parse_fence_info("``mermaid\n").is_none()); // 2 backticks
        assert!(parse_fence_info("plain text\n").is_none());

        assert!(accepts_language("Mermaid"));
        assert!(accepts_language("{.mermaid}"));
        assert!(!accepts_language("merman"));
        assert!(MermaidFence::from_code_block(Some("MERMAID"), "graph TD", 2).is_some());
        assert!(MermaidFence::from_code_block(Some("ts"), "graph TD", 2).is_none());
        assert!(MermaidFence::from_code_block(None, "graph TD", 2).is_none());
    }

    /// MD-008. Upstream cache identity is the block id
    /// (`packages/merman/src/markdown.ts:272-277,322-336`); OC2 additionally
    /// memoizes by `(source, width, theme)` so identical fences at the same
    /// width/theme reuse the render output.
    #[test]
    fn md_008_render_cache_is_keyed_by_source_width_and_theme() {
        let painter = StubPainter::new(vec![]);
        let mut renderer = renderer(painter);
        let fence = fence("mermaid", "graph TD\nA-->B", 1);

        assert!(matches!(
            renderer.render(&fence, 40),
            MermaidOutcome::Rendered(ref frame) if !frame.from_cache
        ));
        assert_eq!(renderer.cache_len(), 1);

        // Same source/width/theme -> cache hit, painter not called again.
        let again = renderer.render(&fence, 40);
        assert!(matches!(
            again,
            MermaidOutcome::Rendered(ref frame) if frame.from_cache
        ));
        assert_eq!(renderer_calls(&renderer), 1);

        // Width participates in the key.
        assert!(matches!(
            renderer.render(&fence, 60),
            MermaidOutcome::Rendered(ref frame) if !frame.from_cache
        ));
        assert_eq!(renderer_calls(&renderer), 2);
        assert_eq!(renderer.cache_len(), 2);

        // Theme participates in the key.
        renderer.set_theme(MermaidTheme::light("opencode"));
        assert!(matches!(
            renderer.render(&fence, 40),
            MermaidOutcome::Rendered(ref frame) if !frame.from_cache
        ));
        assert_eq!(renderer.cache_len(), 3);

        // Effective width is clamped by layoutMaxWidth (default 120).
        assert_eq!(renderer.effective_width(500), DEFAULT_LAYOUT_MAX_WIDTH);
        let narrow = MermaidRenderer::new(StubPainter::new(vec![]), MermaidTheme::default())
            .with_layout_max_width(60);
        assert_eq!(narrow.effective_width(500), 60);
        assert_eq!(narrow.effective_width(30), 30);
        assert_eq!(narrow.effective_width(0), 1);
    }

    fn renderer_calls(renderer: &MermaidRenderer<StubPainter>) -> usize {
        renderer.painter.call_count()
    }

    /// MD-008. An unconfigured painter must fail closed: the fence keeps its
    /// code block (`markdown.ts:316-318` rethrows unknown errors, so OC2
    /// refuses to render rather than guessing).
    #[test]
    fn md_008_renderer_without_painter_falls_back() {
        let mut renderer = MermaidRenderer::without_painter(MermaidTheme::dark("opencode"));
        let outcome = renderer.render(&fence("mermaid", "graph TD\nA-->B\n", 1), 80);
        let fallback = outcome.fallback().expect("fallback");
        assert_eq!(fallback.reason, MermaidFallbackReason::RendererUnavailable);
        assert_eq!(fallback.source, "graph TD\nA-->B\n");
        assert_eq!(fallback.rows(), 3);
        assert_eq!(renderer.cache_len(), 0);
    }

    /// MD-008. `claimLastGood` is released when the block is destroyed
    /// (`markdown.ts:330-335`); our bound is explicit and deterministic.
    #[test]
    fn md_008_forget_block_drops_retained_frame() {
        let painter = StubPainter::new(vec![
            Err(MermaidFailure::UnsupportedSyntax { line: 4 }),
            Ok(DiagramFrameSize::new(10, 3)),
            Err(MermaidFailure::UnsupportedSyntax { line: 5 }),
            Err(MermaidFailure::UnsupportedSyntax { line: 5 }),
        ]);
        let mut renderer = renderer(painter);
        let source = "graph TD\nA-->B\nC-->D\nBAD\n";
        assert!(renderer.render(&fence("mermaid", source, 9), 80).frame().is_some());
        assert_eq!(renderer.last_good_kind(9), Some(MermaidDiagramKind::Flowchart));
        renderer.forget_block(9);
        assert_eq!(renderer.last_good_kind(9), None);
        // Without a retained frame the same syntax error now falls back.
        let outcome = renderer.render(&fence("mermaid", "graph TD\nA-->B\nC-->D\n??\n", 9), 80);
        assert!(outcome.fallback().is_some());
    }

    // ── MD-008: the five non-flow kinds ───────────────────────────────

    fn painted(source: &str, width: usize) -> Result<Vec<String>, MermaidFailure> {
        let kind = detect_kind(source).expect("supported mermaid kind");
        let theme = MermaidTheme::default();
        let request = DiagramRequest {
            kind,
            source,
            width,
            theme: &theme,
        };
        layout_diagram(&request)
    }

    /// MD-008. Upstream: `packages/mermaid/src/gantt/parser.ts` – `title`,
    /// `section`, `dateFormat` directives and `label : tag, id, start, end`
    /// task statements become one bar row per task.
    #[test]
    fn md_008_gantt_layout_paints_tasks_and_sections() {
        let source = "gantt\ntitle release\ndateFormat YYYY-MM-DD\nsection Build\ncompile :done, c1, 2024-01-01, 3d\ntest :active, t1, after c1, 2d";
        let rows = painted(source, 40).expect("gantt rows");
        assert!(rows[0].contains("gantt"), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("compile")), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("test")), "{rows:?}");
        assert_eq!(
            rows.iter().filter(|row| row.contains('█')).count(),
            2,
            "one bar row per task: {rows:?}"
        );
        assert!(rows.iter().all(|row| row.chars().count() <= 40), "{rows:?}");

        // Two dates give an explicit span; a duration-only task is sequential.
        let dated = painted(
            "gantt\ntitle x\nbuild :b, 2024-01-01, 2024-01-05\nship :s, 2d",
            40,
        )
        .expect("dated gantt");
        assert_eq!(dated.iter().filter(|row| row.contains('█')).count(), 2);

        // A task line without any span/duration fails closed at its line
        // (`diagnostics.ts:9-18`).
        assert_eq!(
            painted("gantt\ntitle x\nbuild :done, b, later", 40),
            Err(MermaidFailure::UnsupportedSyntax { line: 3 })
        );
    }

    /// MD-008. Upstream: `packages/mermaid/src/sequence/parser.ts` –
    /// participants and `A->>B: text` / `A-->>B: text` messages paint one
    /// labelled row per statement.
    #[test]
    fn md_008_sequence_layout_paints_participants_and_messages() {
        let source = "sequenceDiagram\ntitle login\nparticipant A as Alice\nA->>B: hello\nB-->>A: world";
        let rows = painted(source, 40).expect("sequence rows");
        assert!(rows[0].contains("sequence"), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("Alice")), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("hello") && row.contains("──▶")), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("world") && row.contains("┄┄▶")), "{rows:?}");
        assert!(rows.iter().all(|row| row.chars().count() <= 40), "{rows:?}");

        // A statement that is neither a message nor a known control line is a
        // syntax error at that line.
        assert_eq!(
            painted("sequenceDiagram\nnot a message", 40),
            Err(MermaidFailure::UnsupportedSyntax { line: 2 })
        );
        // Notes are messages too.
        let notes = painted("sequenceDiagram\nA->>B: hi\nNote over A,B: sync", 40).expect("notes");
        assert!(notes.iter().any(|row| row.contains("note over Alice") || row.contains("note over A, B")), "{notes:?}");
    }

    /// MD-008. Upstream: `packages/mermaid/src/state/parser.ts` – `state X`,
    /// `X : description` and `A --> B` transitions paint the bounded rail
    /// layout with the start marker.
    #[test]
    fn md_008_state_layout_paints_boxes_and_transitions() {
        let source = "stateDiagram-v2\n[*] --> Idle\nIdle --> Running : start\nRunning --> [*]";
        let rows = painted(source, 40).expect("state rows");
        assert!(rows[0].contains("state"), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("●")), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("Idle")), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("Running")), "{rows:?}");
        assert!(rows.len() >= 4, "boxes and rails: {rows:?}");
        assert!(rows.iter().all(|row| row.chars().count() <= 40), "{rows:?}");

        // Descriptions upgrade the node label.
        let described = painted("stateDiagram-v2\nstate Idle\nIdle : waiting", 40).expect("described");
        assert!(described.iter().any(|row| row.contains("waiting")), "{described:?}");

        assert_eq!(
            painted("stateDiagram-v2\nwhat is this", 40),
            Err(MermaidFailure::UnsupportedSyntax { line: 2 })
        );
    }

    /// MD-008. Upstream: `packages/mermaid/src/gitgraph/parser.ts` – commits,
    /// branches, checkouts and merges paint one lane row per branch.
    #[test]
    fn md_008_git_graph_layout_paints_branch_lanes() {
        let source = "gitGraph\ncommit\nbranch dev\ncommit\ncommit\ncheckout main\nmerge dev";
        let rows = painted(source, 40).expect("gitGraph rows");
        assert!(rows[0].contains("gitGraph"), "{rows:?}");
        let main = rows.iter().find(|row| row.starts_with("main")).expect("main lane");
        let dev = rows.iter().find(|row| row.starts_with("dev")).expect("dev lane");
        assert_eq!(dev.matches('●').count(), 2, "{rows:?}");
        assert_eq!(main.matches('●').count(), 2, "initial commit + merge: {rows:?}");
        assert!(rows.iter().all(|row| row.chars().count() <= 40), "{rows:?}");

        assert_eq!(
            painted("gitGraph\nbranch", 40),
            Err(MermaidFailure::UnsupportedSyntax { line: 2 })
        );
    }

    /// MD-008. Upstream: `packages/mermaid/src/timeline/parser.ts` – periods
    /// carry colon-separated events along the timeline axis.
    #[test]
    fn md_008_timeline_layout_paints_periods_and_events() {
        let source = "timeline\ntitle History\n2024 : alpha : beta\n2025 : gamma";
        let rows = painted(source, 40).expect("timeline rows");
        assert!(rows[0].contains("timeline"), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("2024") && row.contains("alpha") && row.contains("beta")), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("2025") && row.contains("gamma")), "{rows:?}");
        assert!(rows.iter().all(|row| row.chars().count() <= 40), "{rows:?}");

        assert_eq!(
            painted("timeline\n: orphan event", 40),
            Err(MermaidFailure::UnsupportedSyntax { line: 2 })
        );
    }

    /// MD-008. Every non-flow layout is bounded: its painted rows stay inside
    /// the requested canvas width (the same `width: "100%"` bound a flowchart
    /// respects) for narrow through wide terminals, and a header-only or
    /// minimal fence never panics. This is the OC2 bound the text-card waiver
    /// in `PARITY_STATUS.md` relies on.
    #[test]
    fn md_008_non_flow_layouts_respect_width_bounds() {
        for source in [
            "gantt\ntitle x\nbuild :done, 2d",
            "gitGraph\ncommit\nbranch dev\ncommit",
            "sequenceDiagram\nA->>B: hi",
            "stateDiagram-v2\n[*] --> S\nS --> [*]",
            "timeline\n2024 : release",
        ] {
            for width in [1usize, 4, 12, 40] {
                let rows = painted(source, width).expect("layout rows");
                assert!(!rows.is_empty(), "{source:?} @ {width}");
                assert!(
                    rows.iter().all(|row| row.chars().count() <= width),
                    "{source:?} @ {width}: {rows:?}"
                );
            }
        }
    }

    /// MD-008. The live `MermaidBlockRenderers` owner keeps **one**
    /// `MermaidRenderer` per block id: the cached frame, the retained
    /// streaming frame and the horizontal drag offset all survive a later
    /// frame repaint (`packages/merman/src/markdown.ts:268-277,322-336`).
    #[test]
    fn md_008_block_renderers_keep_state_across_frames() {
        let painter = StubPainter::new(vec![
            Ok(DiagramFrameSize::new(200, 8)),
            Err(MermaidFailure::UnsupportedSyntax { line: 4 }),
            Ok(DiagramFrameSize::new(12, 3)),
        ]);
        let mut blocks = MermaidBlockRenderers::new(painter, MermaidTheme::dark("opencode"));

        let first = blocks.render(&fence("mermaid", "graph TD\nA-->B", 3), 80);
        let frame = first.frame().expect("wide diagram");
        assert_eq!((frame.width, frame.height), (200, 8));
        assert_eq!(blocks.cache_len(3), 1);
        assert_eq!(
            blocks.viewport(3).expect("viewport").max_scroll_x(),
            120
        );

        // Drag left by 40: scrollX -= dx -> +40.
        assert!(blocks.mouse_down(3, MouseButton::Left, 100).clear_selection);
        assert!(blocks.mouse_drag(3, 60));
        assert_eq!(blocks.scroll_x(3), 40);
        assert!(blocks.mouse_drag(3, 10));
        assert_eq!(blocks.scroll_x(3), 90);
        assert!(blocks.mouse_drag_end(3));
        assert!(blocks.mouse_scroll(3, ScrollDirection::Right));
        assert!(!blocks.mouse_scroll(3, ScrollDirection::Down));

        // Next frame: the streaming source is invalid, so the previous good
        // frame of the same block is retained instead of repainting.
        let second = blocks.render(&fence("mermaid", "graph TD\nA-->B\nC-->D\nBOGUS\n", 3), 80);
        let retained = second.frame().expect("retained frame");
        assert!(retained.retained);
        assert_eq!(retained.source, "graph TD\nA-->B");
        assert_eq!(blocks.scroll_x(3), 90, "drag offset survives the frame");
        assert_eq!(blocks.painter(3).expect("painter").call_count(), 2);

        // Third frame: the unchanged source is a cache hit on the same
        // renderer, so the painter is not called again.
        let third = blocks.render(&fence("mermaid", "graph TD\nA-->B", 3), 80);
        assert!(third.frame().expect("cached frame").from_cache);
        assert_eq!(blocks.painter(3).expect("painter").call_count(), 2);

        // A second block gets its own renderer with independent cache and
        // retained state. `ensure_block` clones the configured painter, so
        // this fresh block starts from the painter's own response queue.
        let other = blocks.render(&fence("mermaid", "graph TD\nZ-->Y", 8), 80);
        assert_eq!(other.frame().expect("second diagram").width, 200);
        assert_eq!(blocks.painter(8).expect("painter").call_count(), 1);
        assert_eq!(blocks.block_count(), 2);
        assert_eq!(blocks.cache_len(8), 1);
        assert_eq!(blocks.scroll_x(8), 0);
        assert_eq!(blocks.scroll_x(3), 90);

        blocks.forget_block(3);
        assert_eq!(blocks.block_count(), 1);
        assert_eq!(blocks.cache_len(3), 0);
        assert_eq!(blocks.last_good_kind(3), None);
    }

    /// MD-008. Two interleaved blocks keep independent cached frames and drag
    /// offsets: one block's render or drag must not corrupt another's retained
    /// state (`packages/merman/src/markdown.ts:268-277,322-336`). This is the
    /// observable reason the owner keeps one `MermaidRenderer` per block id
    /// rather than a single shared renderer.
    #[test]
    fn md_008_interleaved_blocks_keep_independent_scroll_and_cache() {
        let painter = StubPainter::new(vec![Ok(DiagramFrameSize::new(100, 4))]);
        let mut blocks = MermaidBlockRenderers::new(painter, MermaidTheme::dark("oc2"));
        let a = fence("mermaid", "graph TD\nA-->B", 1);
        let b = fence("mermaid", "graph TD\nC-->D", 2);

        blocks.render(&a, 40);
        blocks.render(&b, 40);
        // Each block clones the configured painter, so both viewports start
        // from the same retained width but own distinct scroll offsets.
        assert_eq!(blocks.viewport(1).expect("viewport 1").max_scroll_x(), 60);
        assert_eq!(blocks.viewport(2).expect("viewport 2").max_scroll_x(), 60);

        // Drag only block 1 (`scrollX -= dx` -> +40), leaving block 2 alone.
        assert!(blocks.mouse_down(1, MouseButton::Left, 50).clear_selection);
        assert!(blocks.mouse_drag(1, 10));
        assert_eq!(blocks.scroll_x(1), 40);
        assert_eq!(blocks.scroll_x(2), 0);

        // Re-rendering both blocks is a cache hit on each retained renderer and
        // refits each viewport without losing its independent offset.
        assert!(blocks.render(&a, 40).frame().expect("cached a").from_cache);
        assert!(blocks.render(&b, 40).frame().expect("cached b").from_cache);
        assert_eq!(blocks.scroll_x(1), 40);
        assert_eq!(blocks.scroll_x(2), 0);
        assert_eq!(blocks.painter(1).expect("painter 1").call_count(), 1);
        assert_eq!(blocks.painter(2).expect("painter 2").call_count(), 1);
        assert_eq!(blocks.block_count(), 2);
    }

    /// MD-008. Streaming a non-flow layout: a good gantt frame is retained
    /// when the in-progress append is a syntax error on a trailing line
    /// (`packages/merman/src/markdown.ts:289-315`).
    #[test]
    fn md_008_streaming_gantt_retains_last_good_frame() {
        let good = "gantt\ntitle release\ncompile :done, 2d";
        let mut blocks = MermaidBlockRenderers::live();
        let first = blocks.render(&fence("mermaid", good, 5), 60);
        let frame = first.frame().expect("gantt diagram");
        assert_eq!(frame.kind, MermaidDiagramKind::Gantt);
        assert!(!frame.retained);
        let cells = blocks.cells(5, frame).expect("gantt cells");
        assert!(cells.iter().any(|row| row.contains("compile")), "{cells:?}");

        let partial = "gantt\ntitle release\ncompile :done, 2d\ntest :done,";
        let second = blocks.render(&fence("mermaid", partial, 5), 60);
        let retained = second.frame().expect("retained gantt");
        assert!(retained.retained);
        assert_eq!(retained.source, good);
        assert_eq!(retained.kind, MermaidDiagramKind::Gantt);
    }

    /// MD-008. The live per-block owner paints glyph cells for every one of the
    /// five non-flow layouts (not just a fallback text card). Each block id
    /// keeps its own renderer; `cells` re-lays the retained frame out at the
    /// block's effective width, and the result stays inside the canvas bound.
    #[test]
    fn md_008_block_owner_paints_cells_for_all_five_non_flow_kinds() {
        let cases = [
            (1usize, "gantt\ntitle x\nbuild :done, 2d", "gantt"),
            (2, "gitGraph\ncommit\nbranch dev\ncommit", "gitGraph"),
            (3, "sequenceDiagram\nA->>B: hi", "sequenceDiagram"),
            (4, "stateDiagram-v2\n[*] --> S\nS --> [*]", "stateDiagram-v2"),
            (5, "timeline\n2024 : release", "timeline"),
        ];
        let mut blocks = MermaidBlockRenderers::live();
        for (id, source, header) in cases {
            let outcome = blocks.render(&fence("mermaid", source, id), 40);
            let frame = outcome.frame().unwrap_or_else(|| panic!("{header} did not render"));
            assert!(frame.height > 0, "{header}: empty frame");
            let painted = blocks.cells(id, frame).expect("diagram cells");
            assert!(!painted.is_empty(), "{header}: no rows");
            assert!(painted[0].contains(header), "{header}: {painted:?}");
            assert!(
                painted.iter().all(|row| row.chars().count() <= 40),
                "{header} exceeds canvas: {painted:?}"
            );
        }
        assert_eq!(blocks.block_count(), 5);
    }
}
