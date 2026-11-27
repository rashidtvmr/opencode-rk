#![forbid(unsafe_code)]
//! Bounded, additive Markdown styling runs over canonical sanitized source rows.
//!
//! Text and row layout remain owned by native_view_chat. Runs never parse a
//! painted rail/frame, never alter blank rows, and reset fence state per part.
//! Cluster, code and URL spans are lossless: run byte boundaries snap to the
//! shared display-cluster edges (mid-cluster starts advance, mid-cluster ends
//! retreat), fenced rows carry a full-row code run, and the raw URL byte span
//! is preserved even when the URL bound makes a link non-clickable.

use crate::native_view_layout::visit_unpadded_cells;
use crate::native_transcript::strip_ansi;

pub const MAX_INPUT_BYTES: usize = 32 * 1024;
pub const MAX_RUNS_PER_ROW: usize = 64;
pub const MAX_URL_BYTES: usize = 2 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartKind {
    Prose,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownMode {
    Rendered,
    Source,
}

impl Default for MarkdownMode {
    fn default() -> Self { Self::Rendered }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunKind {
    Bold,
    Italic,
    Code,
    Link,
}

pub const BOLD: u32 = 1;
pub const ITALIC: u32 = 2;
pub const CODE: u32 = 4;
pub const LINK: u32 = 8;
/// Inline raw code receives upstream base background; fenced/block code does not.
pub const CODE_BLOCK: u32 = 16;
// Color-only roles (`generateSyntax`, `packages/theme/src/tui/syntax.ts:46-71`)
// need their own bits because the painter owns the token color, not the text.
/// `markup.heading.*` (heading color; `HEADING1` also underlines).
pub const HEADING: u32 = 32;
pub const HEADING1: u32 = 64;
/// `markup.link.label` (linkText color, distinct from the link itself).
pub const LINK_TEXT: u32 = 128;
/// `markup.quote` (blockQuote color, italic).
pub const QUOTE: u32 = 256;
/// `markup.list` (listItem color for the marker).
pub const LIST: u32 = 512;
/// Rule/table glyphs (horizontalRule color).
pub const RULE: u32 = 1024;
/// `markup.strikethrough` (muted color).
pub const STRIKE: u32 = 2048;
/// Bounded lexical fallback token classes for fenced code. Upstream colors
/// code through tree-sitter scopes (`generateSyntax`,
/// `packages/theme/src/tui/syntax.ts`); the native painter keeps a closed
/// lexical classifier instead and never invents a scope it cannot justify from
/// the line itself.
pub const SYN_COMMENT: u32 = 4096;
pub const SYN_KEYWORD: u32 = 8192;
pub const SYN_STRING: u32 = 16384;
pub const SYN_NUMBER: u32 = 32768;
/// `function`/`variable.member`/`constructor` — `syntax.function`
/// (`syntax.ts:104,116`).
pub const SYN_FUNCTION: u32 = 1 << 18;
/// `type`/`module`/`class`/`namespace` — `syntax.type_name` (`syntax.ts:118`).
pub const SYN_TYPE: u32 = 1 << 19;
/// `boolean`/`constant` — resolves to the `syntax.number` color
/// (`syntax.ts:83`), not the keyword color.
pub const SYN_CONSTANT: u32 = 1 << 20;
/// `property`/`field`/`variable.member` — `syntax.variable`
/// (`syntax.ts:113-115`).
pub const SYN_PROPERTY: u32 = 1 << 21;
pub const SYN_MASK: u32 = SYN_COMMENT
    | SYN_KEYWORD
    | SYN_STRING
    | SYN_NUMBER
    | SYN_FUNCTION
    | SYN_TYPE
    | SYN_CONSTANT
    | SYN_PROPERTY;
/// MSG-005: the accent-filled label box of a user message chip
/// (`component/prompt/index.tsx` skill/file chips). Painted with the accent
/// background and the panel foreground.
pub const CHIP_ACCENT: u32 = 1 << 16;
/// MSG-005: the muted chip name following the label box.
pub const CHIP_NAME: u32 = 1 << 17;
/// MSG-005: every chip run flag.
pub const CHIP_MASK: u32 = CHIP_ACCENT | CHIP_NAME;

/// Closed keyword set for the lexical fallback. Matched case-sensitively on
/// whole identifier words; anything outside stays plain code color.
const CODE_KEYWORDS: &[&str] = &[
    "fn", "let", "const", "var", "return", "if", "else", "for", "while", "loop", "match",
    "struct", "enum", "impl", "pub", "use", "mod", "trait", "where", "def", "class", "import",
    "from", "function", "await", "async", "self", "new",
    "try", "catch", "throw", "except", "yield", "static", "final", "void", "int", "float",
    "bool", "break", "continue", "lambda", "type", "interface",
];

/// Literal spellings upstream captures as `boolean`/`constant`
/// (`syntax.ts:83` -> `syntax.number`) rather than `keyword`. Matching them as
/// keywords would paint them italic, which upstream does not.
const CODE_CONSTANTS: &[&str] = &["true", "false", "null", "nil", "none"];

/// TOOL-011: TypeScript-specific keyword capture set (`syntax.ts:46-71`,
/// tree-sitter `typescript` scopes). A superset of [`CODE_KEYWORDS`] plus the
/// TS-only spellings, kept **separate** from the base set so the execute
/// dialog's wider capture never changes fenced-code lexing for ordinary
/// markdown — a bare `string`/`number` stays plain outside the dialog. It is a
/// standalone table (not concatenated at runtime) so the per-line classifier
/// stays allocation-free, and it still only paints whole identifier words.
const TS_KEYWORDS: &[&str] = &[
    "fn", "let", "const", "var", "return", "if", "else", "for", "while", "loop", "match",
    "struct", "enum", "impl", "pub", "use", "mod", "trait", "where", "def", "class", "import",
    "from", "function", "await", "async", "self", "new",
    "try", "catch", "throw", "except", "yield", "static", "final", "void", "int", "float",
    "bool", "break", "continue", "lambda", "type", "interface",
    "export", "default", "extends", "implements", "readonly", "as", "typeof", "instanceof",
    "number", "string", "boolean", "satisfies", "keyof", "infer",
];
/// Superset of [`CODE_CONSTANTS`] plus `undefined`.
const TS_CONSTANTS: &[&str] = &["true", "false", "null", "nil", "none", "undefined"];

/// True when the identifier starting at `at` is a member of the expression
/// immediately before it (`foo.bar`); upstream's `member_expression` has no
/// space before the dot either.
fn receiver_dot(bytes: &[u8], at: usize) -> bool {
    at > 0 && bytes[at - 1] == b'.'
}

/// True when the next non-space byte is `(`, i.e. a call or definition head.
fn followed_by_open_paren(bytes: &[u8], end: usize) -> bool {
    bytes[end..]
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| *byte == b'(')
}

/// One bounded lexical pass over a single sanitized code line. Returns
/// disjoint byte intervals with exactly one `SYN_*` bit each; unlisted bytes
/// stay plain code. Escapes inside strings are consumed so a quote never ends
/// a string it belongs to.
#[must_use]
pub fn code_token_spans(text: &str) -> Vec<(usize, usize, u32)> {
    code_token_spans_with(text, CODE_KEYWORDS, CODE_CONSTANTS)
}

/// One bounded lexical pass with an explicit keyword/literal set. Shared by
/// the base fenced-code classifier and the opt-in TypeScript capture set so
/// the two can never drift in their tokenization, only in what they classify.
fn code_token_spans_with(
    text: &str,
    keywords: &[&str],
    constants: &[&str],
) -> Vec<(usize, usize, u32)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < text.len() {
        let byte = bytes[at];
        let comment = if byte == b'/' && bytes.get(at + 1) == Some(&b'/') {
            Some(at)
        } else if byte == b'#' && (at == 0 || bytes[at - 1].is_ascii_whitespace()) {
            Some(at)
        } else {
            None
        };
        if let Some(start) = comment {
            out.push((start, text.len(), SYN_COMMENT));
            break;
        }
        match byte {
            b'"' | b'\'' | b'`' => {
                let mut end = at + 1;
                while end < text.len() {
                    if bytes[end] == b'\\' {
                        end += 2;
                        continue;
                    }
                    if bytes[end] == byte {
                        end += 1;
                        break;
                    }
                    end += 1;
                }
                let end = end.min(text.len());
                out.push((at, end, SYN_STRING));
                at = end;
            }
            b'0'..=b'9' => {
                let mut end = at;
                while end < text.len()
                    && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'.' | b'_'))
                {
                    end += 1;
                }
                out.push((at, end, SYN_NUMBER));
                at = end;
            }
            _ if byte == b'_' || byte.is_ascii_alphabetic() || byte >= 0x80 => {
                let mut end = at;
                while end < text.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || bytes[end] == b'_'
                        || bytes[end] >= 0x80)
                {
                    end += 1;
                }
                let word = &text[at..end];
                // Closed, line-local classification only: keyword, literal,
                // member, call/definition head, or an uppercase-lead type
                // name. A bare identifier stays unclassified (plain code
                // color) instead of being guessed into a scope.
                let class = if keywords.contains(&word) {
                    SYN_KEYWORD
                } else if constants.contains(&word) {
                    SYN_CONSTANT
                } else if receiver_dot(bytes, at) {
                    SYN_PROPERTY
                } else if followed_by_open_paren(bytes, end) {
                    SYN_FUNCTION
                } else if word.as_bytes().first().is_some_and(|byte| byte.is_ascii_uppercase()) {
                    SYN_TYPE
                } else {
                    0
                };
                if class != 0 {
                    out.push((at, end, class));
                }
                at = end;
            }
            _ => at += 1,
        }
    }
    out
}

/// [`Self::code_token_spans`] snapped to display-cell offsets on the same
/// line, so wrapped code chunks can paint token color without splitting a
/// cluster.
#[must_use]
pub fn code_token_cell_spans(text: &str) -> Vec<(usize, usize, u32)> {
    code_token_spans(text)
        .into_iter()
        .map(|(start, end, flags)| {
            (byte_cell_offset(text, start), byte_cell_offset(text, end), flags)
        })
        .filter(|(start, end, _)| start < end)
        .collect()
}

/// TOOL-011: [`Self::code_token_cell_spans`] with the TypeScript capture set
/// (`TS_KEYWORDS`/`TS_CONSTANTS`). Used only by the execute dialog's code
/// block; ordinary fenced code keeps the narrower base set. Byte intervals
/// are snapped to display cells exactly like [`Self::code_token_cell_spans`].
#[must_use]
pub fn typescript_token_cell_spans(text: &str) -> Vec<(usize, usize, u32)> {
    code_token_spans_with(text, TS_KEYWORDS, TS_CONSTANTS)
        .into_iter()
        .map(|(start, end, flags)| {
            (byte_cell_offset(text, start), byte_cell_offset(text, end), flags)
        })
        .filter(|(start, end, _)| start < end)
        .collect()
}

/// The JSON capture set. A quoted string immediately followed by `:` is an
/// object key and is captured as a `property`/`variable.member` token
/// (`syntax.ts:113-115`), not as a generic string literal; every other string,
/// number and literal is classified exactly like [`code_token_spans`]. Byte
/// intervals are snapped to display cells just like [`code_token_cell_spans`],
/// so a JSON block can be wrapped without splitting a cluster.
#[must_use]
pub fn json_token_cell_spans(text: &str) -> Vec<(usize, usize, u32)> {
    let bytes = text.as_bytes();
    let mut spans = code_token_spans(text);
    for (start, end, flags) in &mut spans {
        if *flags == SYN_STRING {
            let mut at = *end;
            while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            if bytes.get(at) == Some(&b':') {
                *flags = SYN_PROPERTY;
            }
        }
    }
    spans
        .into_iter()
        .map(|(start, end, flags)| {
            (byte_cell_offset(text, start), byte_cell_offset(text, end), flags)
        })
        .filter(|(start, end, _)| start < end)
        .collect()
}

/// A style interval on a sanitized source row. `start..end` is the source
/// interval used by projection; rendered concealment is derived separately.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownRun {
    pub start: usize,
    pub end: usize,
    pub start_cell: usize,
    pub end_cell: usize,
    pub kind: RunKind,
    /// Oversized URLs are deliberately non-clickable (`None`), never truncated.
    pub url: Option<String>,
    /// Raw URL byte span in the sanitized source row; preserved losslessly
    /// even when [`Self::url`] is `None`.
    pub url_span: Option<(usize, usize)>,
    /// Combined OpenTUI TextAttributes-compatible flags.
    pub flags: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledSourceRow {
    /// Sanitized source content, without caller decoration.
    pub text: String,
    /// True for fenced-code rows under the part-local strict fence state.
    pub code: bool,
    pub runs: Vec<MarkdownRun>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownPart {
    pub kind: PartKind,
    pub rows: Vec<StyledSourceRow>,
    pub truncated: bool,
}

/// Sanitize the whole bounded message before splitting lines, matching the
/// canonical ANSI-state-across-newlines behavior. `Plain` preserves every
/// blank row but never assigns Markdown styles. Fence state is part-local.
pub fn parse_part(kind: PartKind, input: &str) -> MarkdownPart {
    let bounded = clip_utf8_prefix(input, MAX_INPUT_BYTES);
    let truncated = input.len() > bounded.len();
    let sanitized = strip_ansi(bounded);
    let mut fence: Option<(char, usize)> = None;
    let mut rows = Vec::new();
    for line in sanitized.split('\n') {
        let mut runs = Vec::new();
        if kind == PartKind::Prose {
            let was_fenced = fence.is_some();
            let mut code = was_fenced;
            if let Some((marker, count, trailing)) = fence_marker(line) {
                match fence {
                    Some((open, minimum))
                        if marker == open
                            && count >= minimum
                            && trailing.bytes().all(|b| matches!(b, b' ' | b'\t')) =>
                    {
                        fence = None;
                        code = true;
                    }
                    None => {
                        fence = Some((marker, count));
                        code = true;
                    }
                    _ => {}
                }
            }
            let visible = if code {
                sanitize_code_line(line)
            } else {
                sanitize_prose_line(line)
            };
            if code {
                push_full(&visible, RunKind::Code, &mut runs);
            } else {
                let bounds = cluster_boundaries(&visible);
                scan_inline(&visible, 0, visible.len(), 0, &bounds, &mut runs);
                runs.sort_by_key(|run| (run.start, std::cmp::Reverse(run.end)));
                runs.truncate(MAX_RUNS_PER_ROW);
            }
            rows.push(StyledSourceRow { text: visible, code, runs });
        } else {
            rows.push(StyledSourceRow { text: line.to_owned(), code: false, runs });
        }
    }
    MarkdownPart { kind, rows, truncated }
}

/// Render one sanitized prose row according to the production Markdown mode.
/// Source mode intentionally preserves the exact sanitized row and its source
/// intervals; rendered mode conceals only complete inline delimiters.
pub fn display_row(mode: MarkdownMode, text: &str, runs: &[MarkdownRun]) -> String {
    match mode {
        MarkdownMode::Rendered => conceal_inline_row(text, runs),
        MarkdownMode::Source => text.to_owned(),
    }
}

/// Rebase source-cell runs through an explicit caller prefix and clipping
/// window. The caller supplies the undecorated source row, not a painted row.
pub fn project_row(
    source_row: &str,
    runs: &[MarkdownRun],
    source_start_cell: usize,
    prefix_cells: usize,
    clip_cells: usize,
) -> Vec<MarkdownRun> {
    let source_end_cell = source_start_cell.saturating_add(clip_cells);
    let mut projected = Vec::new();
    for run in runs.iter().take(MAX_RUNS_PER_ROW) {
        let start = run.start_cell.max(source_start_cell);
        let end = run.end_cell.min(source_end_cell);
        if start >= end || run.start >= source_row.len() || run.end > source_row.len() {
            continue;
        }
        let mut copy = run.clone();
        copy.start_cell = prefix_cells.saturating_add(start - source_start_cell);
        copy.end_cell = prefix_cells.saturating_add(end - source_start_cell);
        projected.push(copy);
    }
    projected
}

/// Return the rendered inline row for Markdown's conceal mode. Only complete
/// bold, italic, and code runs lose their delimiters; unmatched and escaped
/// delimiters remain literal source, which is required while assistant text
/// is streaming. `Link` is deliberately not concealed here: links need a
/// separate renderer/action projection and this package must not fabricate one.
pub fn conceal_inline_row(text: &str, runs: &[MarkdownRun]) -> String {
    let mut hidden = Vec::new();
    for run in runs {
        let marker = match run.kind {
            RunKind::Bold => "**",
            RunKind::Italic => "*",
            RunKind::Code => "`",
            RunKind::Link => continue,
        };
        if run.start < marker.len() || run.end > text.len() {
            continue;
        }
        if text.get(run.start - marker.len()..run.start) == Some(marker)
            && text.get(run.end..run.end + marker.len()) == Some(marker)
        {
            hidden.push((run.start - marker.len(), run.start));
            hidden.push((run.end, run.end + marker.len()));
        }
    }
    hidden.sort_unstable();
    hidden.dedup();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (start, end) in hidden {
        if start < cursor { continue; }
        out.push_str(&text[cursor..start]);
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn sanitize_prose_line(line: &str) -> String {
    line.chars().map(|ch| if ch.is_control() { ' ' } else { ch }).collect()
}

fn sanitize_code_line(line: &str) -> String {
    let safe: String = line.chars().map(|ch| if ch.is_control() && ch != '\t' { ' ' } else { ch }).collect();
    let mut output = String::with_capacity(safe.len());
    let mut column = 0usize;
    for segment in safe.split_inclusive('\t') {
        let (text, tab) = segment.strip_suffix('\t').map_or((segment, false), |part| (part, true));
        visit_unpadded_cells(text, MAX_INPUT_BYTES, |glyph, cells| {
            output.push_str(glyph);
            column = column.saturating_add(cells);
        });
        if tab {
            let spaces = 8 - column % 8;
            output.extend(std::iter::repeat_n(' ', spaces));
            column = column.saturating_add(spaces);
        }
    }
    output
}

fn clip_utf8_prefix(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn fence_marker(line: &str) -> Option<(char, usize, &str)> {
    let indent = line.bytes().take_while(|b| *b == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let marker = rest.chars().next()?;
    if !matches!(marker, '`' | '~') {
        return None;
    }
    let count = rest.bytes().take_while(|b| *b == marker as u8).count();
    if count < 3 {
        return None;
    }
    let trailing = &rest[count..];
    if marker == '`' && trailing.contains('`') {
        return None;
    }
    Some((marker, count, trailing))
}

fn push_full(line: &str, kind: RunKind, out: &mut Vec<MarkdownRun>) {
    if line.is_empty() {
        return;
    }
    let cells = cell_width(line);
    out.push(MarkdownRun {
        start: 0,
        end: line.len(),
        start_cell: 0,
        end_cell: cells,
        kind,
        url: None,
        url_span: None,
        flags: CODE | CODE_BLOCK,
    });
}

fn cell_width(text: &str) -> usize {
    visit_unpadded_cells(text, text.len(), |_, _| {})
}

/// Shared display-cluster byte edges for the sanitized row: 0, each cluster
/// end, and the end sentinel. Walks the same segmentation as cell measurement
/// so a style span can never split a displayed cluster. Assumes sanitized
/// input (glyph bytes equal source bytes).
fn cluster_boundaries(text: &str) -> Vec<usize> {
    let mut bounds = Vec::with_capacity(16);
    bounds.push(0usize);
    let mut consumed = 0usize;
    visit_unpadded_cells(text, text.len(), |glyph, _| {
        consumed += glyph.len();
        bounds.push(consumed);
    });
    bounds
}

/// Conservative start snap: advance to the first cluster edge at or after
/// `byte`, never styling half a cluster from its middle.
fn snap_start(text: &str, byte: usize, bounds: &[usize]) -> usize {
    bounds.iter().copied().find(|b| *b >= byte).unwrap_or(text.len())
}

/// Conservative end snap: retreat to the last cluster edge at or before `byte`.
fn snap_end(text: &str, byte: usize, bounds: &[usize]) -> usize {
    bounds.iter().rev().copied().find(|b| *b <= byte).unwrap_or(0)
}

fn byte_cell_offset(text: &str, byte: usize) -> usize {
    if byte == 0 {
        return 0;
    }
    let byte = byte.min(text.len());
    let mut consumed = 0usize;
    let mut cells = 0usize;
    visit_unpadded_cells(text, text.len(), |glyph, width| {
        if consumed < byte && consumed + glyph.len() <= byte {
            consumed += glyph.len();
            cells += width;
        }
    });
    cells
}

fn next_char(text: &str, byte: usize) -> usize {
    text[byte..]
        .chars()
        .next()
        .map(|ch| byte + ch.len_utf8())
        .unwrap_or(text.len())
}

fn escaped(text: &str, at: usize) -> bool {
    let bytes = text.as_bytes();
    let mut i = at;
    let mut slashes = 0;
    while i > 0 && bytes[i - 1] == b'\\' {
        slashes += 1;
        i -= 1;
    }
    slashes % 2 == 1
}

fn find_unescaped(text: &str, delimiter: &str, start: usize, end: usize) -> Option<usize> {
    let mut at = start;
    while at + delimiter.len() <= end {
        if text[at..end].starts_with(delimiter) && !escaped(text, at) {
            return Some(at);
        }
        at = next_char(text, at);
    }
    None
}

/// A closer `*`/`**` must be right-flanking: the preceding character exists
/// and is not whitespace. Candidates that fail are skipped, not accepted.
fn right_flanking(text: &str, at: usize) -> bool {
    match text[..at].chars().next_back() {
        Some(ch) => !ch.is_whitespace(),
        None => false,
    }
}

/// An opener `*`/`**` must be left-flanking: the first content character
/// exists and is not whitespace, so a leftover delimiter from a longer run
/// (for example the stray `*` after `\**literal**`) cannot open emphasis.
fn opener_flanking(text: &str, content_start: usize, end: usize) -> bool {
    match text[content_start..end].chars().next() {
        Some(ch) => !ch.is_whitespace(),
        None => false,
    }
}

fn find_closer(text: &str, delimiter: &str, start: usize, end: usize) -> Option<usize> {
    let mut at = start;
    while at + delimiter.len() <= end {
        if text[at..end].starts_with(delimiter)
            && !escaped(text, at)
            && right_flanking(text, at)
        {
            return Some(at);
        }
        at = next_char(text, at);
    }
    None
}

fn scan_inline(
    text: &str,
    start: usize,
    end: usize,
    parent: u32,
    bounds: &[usize],
    out: &mut Vec<MarkdownRun>,
) {
    let mut at = start;
    while at < end && out.len() < MAX_RUNS_PER_ROW {
        if text.as_bytes()[at] == b'\\' {
            let slash = at;
            at = next_char(text, at);
            if at < end {
                let escaped_at = at;
                at = next_char(text, at);
                // Consume the entire escaped delimiter run. This prevents the
                // second star in \**literal** from falling through as a
                // single-star opener. Backticks and single stars retain their
                // ordinary escaped-byte behavior.
                if text[escaped_at..end].starts_with("**") {
                    at = next_char(text, at);
                }
                let _ = slash;
            }
            continue;
        }
        let (delimiter, kind, flags) = if text[at..end].starts_with("**") {
            ("**", RunKind::Bold, BOLD)
        } else if text.as_bytes()[at] == b'`' {
            ("`", RunKind::Code, CODE)
        } else if text.as_bytes()[at] == b'*' {
            ("*", RunKind::Italic, ITALIC)
        } else {
            if text.as_bytes()[at] == b'[' {
                if let Some(close) = find_unescaped(text, "](", at + 1, end) {
                    if let Some(finish) = find_unescaped(text, ")", close + 2, end) {
                        if close > at + 1 {
                            let raw_url = &text[close + 2..finish];
                            let url = (raw_url.len() <= MAX_URL_BYTES).then(|| raw_url.to_owned());
                            push_run(
                                text,
                                at + 1,
                                close,
                                RunKind::Link,
                                LINK | parent,
                                url,
                                Some((close + 2, finish)),
                                bounds,
                                out,
                            );
                            scan_inline(text, at + 1, close, parent | LINK, bounds, out);
                            at = finish + 1;
                            continue;
                        }
                    }
                }
            }
            at = next_char(text, at);
            continue;
        };
        if delimiter != "`" && !opener_flanking(text, at + delimiter.len(), end) {
            at = next_char(text, at);
            continue;
        }
        let content_start = at + delimiter.len();
        if content_start < end {
            let close = if delimiter == "`" {
                find_unescaped(text, delimiter, content_start, end)
            } else {
                find_closer(text, delimiter, content_start, end)
            };
            if let Some(close) = close {
                if close > content_start {
                    push_run(text, content_start, close, kind, parent | flags, None, None, bounds, out);
                    if kind != RunKind::Code {
                        scan_inline(text, content_start, close, parent | flags, bounds, out);
                    }
                    at = close + delimiter.len();
                    continue;
                }
            }
        }
        at = next_char(text, at);
    }
}

#[allow(clippy::too_many_arguments)]
fn push_run(
    text: &str,
    start: usize,
    end: usize,
    kind: RunKind,
    flags: u32,
    url: Option<String>,
    url_span: Option<(usize, usize)>,
    bounds: &[usize],
    out: &mut Vec<MarkdownRun>,
) {
    if out.len() >= MAX_RUNS_PER_ROW {
        return;
    }
    let start = snap_start(text, start, bounds);
    let end = snap_end(text, end, bounds);
    if start >= end {
        return;
    }
    out.push(MarkdownRun {
        start,
        end,
        start_cell: byte_cell_offset(text, start),
        end_cell: byte_cell_offset(text, end),
        kind,
        url,
        url_span,
        flags,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_rows_and_part_local_fence_state_are_preserved() {
        let parsed = parse_part(PartKind::Prose, "before\n\n~~~rust\n**literal**\n~~~~\nafter");
        // Six source lines split into exactly six rows; the blank row stays.
        assert_eq!(parsed.rows.len(), 6);
        assert!(parsed.rows[1].runs.is_empty());
        assert_eq!(parsed.rows[3].runs[0].kind, RunKind::Code);
        let next = parse_part(PartKind::Prose, "**bold**");
        assert_eq!(next.rows[0].runs[0].kind, RunKind::Bold);
    }

    #[test]
    fn strict_fence_closer_and_plain_content() {
        let parsed = parse_part(PartKind::Prose, "~~~~lang\n~~~\ntext\n~~~~  \n**bold**");
        assert_eq!(parsed.rows[2].runs[0].kind, RunKind::Code);
        assert_eq!(parsed.rows[4].runs[0].kind, RunKind::Bold);
        let plain = parse_part(PartKind::Plain, "**not styled**\n\n");
        assert_eq!(plain.rows.len(), 3);
        assert!(plain.rows.iter().all(|row| row.runs.is_empty()));
    }

    #[test]
    fn complete_message_ansi_sanitization_and_unicode_cells() {
        let parsed = parse_part(PartKind::Prose, "\x1b]8;;bad\ncontinued\x07é **界**");
        assert_eq!(parsed.rows.len(), 1);
        let run = &parsed.rows[0].runs[0];
        assert_eq!(run.kind, RunKind::Bold);
        // é (1 cell) + space (1) + ** (2) place 界 at source cells 4..6.
        assert_eq!(run.start_cell, 4);
        assert_eq!(run.end_cell, 6);
    }

    #[test]
    fn escapes_and_url_bound_are_safe() {
        let parsed = parse_part(PartKind::Prose, r"\**literal** **bold** [x](https://example.test)");
        assert!(parsed.rows[0].runs.iter().all(|run| run.kind != RunKind::Italic));
        assert_eq!(display_row(MarkdownMode::Source, &parsed.rows[0].text, &parsed.rows[0].runs), r"\**literal** **bold** [x](https://example.test)");
        assert_eq!(display_row(MarkdownMode::Rendered, &parsed.rows[0].text, &parsed.rows[0].runs), r"\**literal** bold [x](https://example.test)");
        assert_eq!(parsed.rows[0].runs.iter().filter(|run| run.kind == RunKind::Bold).count(), 1);
        assert_eq!(parsed.rows[0].runs.iter().find(|run| run.kind == RunKind::Link).unwrap().url.as_deref(), Some("https://example.test"));
        let huge = format!("[x]({})", "u".repeat(MAX_URL_BYTES + 1));
        assert!(parse_part(PartKind::Prose, &huge).rows[0].runs[0].url.is_none());
    }

    #[test]
    fn projected_runs_clip_prefix_without_paint_inference() {
        let parsed = parse_part(PartKind::Prose, "**界**");
        // The bold run covers 界 at source cells 2..4; the clip window starts
        // at that actual source position and shows one cell behind 3 prefix cells.
        let runs = project_row(&parsed.rows[0].text, &parsed.rows[0].runs, 2, 3, 1);
        assert_eq!(runs[0].start_cell, 3);
        assert_eq!(runs[0].end_cell, 4);
        // A marker-only window (source cells 0..1) carries no style run.
        let none = project_row(&parsed.rows[0].text, &parsed.rows[0].runs, 0, 3, 1);
        assert!(none.is_empty());
    }

    #[test]
    fn cluster_boundaries_and_conservative_snapping_are_lossless() {
        assert_eq!(cluster_boundaries("**界**"), vec![0, 1, 2, 5, 6, 7]);
        let bounds = cluster_boundaries("界x");
        assert_eq!(snap_start("界x", 1, &bounds), 3);
        assert_eq!(snap_end("界x", 2, &bounds), 0);
    }

    #[test]
    fn url_span_is_lossless_even_when_url_is_not_clickable() {
        let raw = format!("[label]({})", "u".repeat(MAX_URL_BYTES + 1));
        let parsed = parse_part(PartKind::Prose, &raw);
        let row = &parsed.rows[0];
        let run = &row.runs[0];
        assert_eq!(run.kind, RunKind::Link);
        assert!(run.url.is_none());
        let (span_start, span_end) = run.url_span.expect("url span preserved");
        assert_eq!(&row.text[span_start..span_end], "u".repeat(MAX_URL_BYTES + 1).as_str());
    }

    #[test]
    fn fenced_code_runs_cover_the_full_visible_row_losslessly() {
        let parsed = parse_part(PartKind::Prose, "~~~\n\tab\n~~~");
        let row = &parsed.rows[1];
        assert_eq!(row.text, "        ab");
        let run = &row.runs[0];
        assert_eq!(run.kind, RunKind::Code);
        assert_eq!(run.start, 0);
        assert_eq!(run.end, row.text.len());
        assert_eq!(run.start_cell, 0);
        assert_eq!(run.end_cell, cell_width(&row.text));
    }

    #[test]
    fn escaped_delimiters_make_forward_progress_without_runs() {
        for (input, expected) in [(r"\**literal**", r"\**literal**"), (r"\*literal*", r"\*literal*"), (r"\`code`", r"\`code`"), (r"é \**界** *ok*", r"é \**界** ok")] {
            let parsed = parse_part(PartKind::Prose, input);
            assert!(parsed.rows[0].runs.iter().all(|run| run.kind != RunKind::Italic || input.contains("*ok*")));
            assert_eq!(display_row(MarkdownMode::Rendered, &parsed.rows[0].text, &parsed.rows[0].runs), expected);
        }
        let nested = parse_part(PartKind::Prose, r"\**literal** **bold** `code`");
        assert_eq!(display_row(MarkdownMode::Rendered, &nested.rows[0].text, &nested.rows[0].runs), r"\**literal** bold code");
    }

    #[test]
    fn conceal_complete_inline_runs_but_preserve_incomplete_and_escaped_source() {
        let parsed = parse_part(PartKind::Prose, "**bold** *italic* `code` **unfinished");
        assert_eq!(conceal_inline_row(&parsed.rows[0].text, &parsed.rows[0].runs),
            "bold italic code **unfinished");
        let escaped = parse_part(PartKind::Prose, r"\**literal**");
        assert_eq!(conceal_inline_row(&escaped.rows[0].text, &escaped.rows[0].runs), r"\**literal**");
    }

    /// MD-004. Upstream `Markdown.ts:466-472`: concealment is a render-time
    /// style switch that keeps block state, so the source toggle returns the
    /// exact sanitized row while the source-cell runs (the anchor geometry) are
    /// unchanged. `session/index.tsx:244` defaults the mode to `"rendered"`.
    #[test]
    fn md_004_mode_toggle_preserves_source_bytes_and_cell_geometry() {
        let parsed = parse_part(PartKind::Prose, "**界** and `x`");
        let row = &parsed.rows[0];
        let rendered = display_row(MarkdownMode::Rendered, &row.text, &row.runs);
        let source = display_row(MarkdownMode::Source, &row.text, &row.runs);
        assert_eq!(source, "**界** and `x`");
        assert_eq!(rendered, "界 and x");
        assert_eq!(MarkdownMode::default(), MarkdownMode::Rendered);

        // Concealment removes only delimiter bytes: no other source bytes or
        // cell offsets change, and every run survives the toggle.
        let bold = row.runs.iter().find(|run| run.kind == RunKind::Bold).unwrap();
        let code = row.runs.iter().find(|run| run.kind == RunKind::Code).unwrap();
        assert_eq!(bold.start_cell, 2);
        assert_eq!(bold.end_cell, 4);
        assert_eq!(code.start_cell, cell_width(r"**界** and `"));
        assert_eq!(code.end_cell, code.start_cell + 1);

        // A narrow reflow window maps the same run onto shifted cell offsets
        // without changing its width, so selection anchors stay stable.
        let window = project_row(&row.text, &row.runs, bold.start_cell, 3, 1);
        assert_eq!(window[0].start_cell, 3);
        assert_eq!(window[0].end_cell, 4);
    }

    /// THEME-08: fenced code lexes into bounded SYN_* token runs with
    /// cluster-aligned cell offsets.
    #[test]
    fn theme08_code_tokens_lex_to_cell_aligned_spans() {
        let parsed = parse_part(PartKind::Prose, "~~~rust\nlet n = 42; // total\n~~~");
        let code_row = &parsed.rows[1];
        let tokens = code_token_spans(&code_row.text);
        assert_eq!(tokens[0], (0, 3, SYN_KEYWORD), "`let` is a keyword");
        assert_eq!(
            tokens.iter().find(|token| token.2 == SYN_NUMBER).map(|token| &code_row.text[token.0..token.1]),
            Some("42")
        );
        let cell_spans = code_token_cell_spans(&code_row.text);
        assert!(cell_spans
            .iter()
            .all(|(start, end, _)| start < end && *end <= cell_width(&code_row.text)));
        // Strings keep escapes inside the span and comments run to end of line.
        let mixed = code_token_spans(r#"x = "a\"b" # tail"#);
        assert_eq!(mixed[0], (4, 10, SYN_STRING), r#"escaped quote stays in "a\"b""#);
        assert_eq!(mixed[1], (11, 17, SYN_COMMENT), "# comment runs to end of line");
        // Cell offsets stay cluster-aligned for wide glyphs: the string starts
        // at cell 2 (after the 2-cell `界`), not byte 3.
        let wide = code_token_cell_spans("界\"x\"");
        assert_eq!(wide, vec![(2, 5, SYN_STRING)]);
    }

    /// THEME-08 breadth: the lexical classifier distinguishes the capture
    /// classes upstream paints with distinct token colors — `function`
    /// (`syntax.function`), `type`/`class` (`syntax.type_name`),
    /// `boolean`/`constant` (`syntax.number`) and `property`/`field`
    /// (`syntax.variable`) — and never fabricates one for a bare identifier.
    #[test]
    fn theme08_lexical_capture_classes_match_upstream_scopes() {
        let class_of = |line: &str, needle: &str| {
            let at = line.find(needle).expect("needle in line");
            code_token_spans(line)
                .into_iter()
                .find(|(start, end, _)| *start == at && *end == at + needle.len())
                .map(|(_, _, class)| class)
        };
        assert_eq!(class_of("fn main() {", "main"), Some(SYN_FUNCTION), "definition head");
        assert_eq!(class_of("count = len(xs)", "len"), Some(SYN_FUNCTION), "call head");
        assert_eq!(class_of("let value: String", "String"), Some(SYN_TYPE), "uppercase type");
        assert_eq!(class_of("ok = true", "true"), Some(SYN_CONSTANT), "boolean is a constant");
        assert_eq!(class_of("x = user.name", "name"), Some(SYN_PROPERTY), "member access");
        assert_eq!(class_of("x = total", "total"), None, "bare identifier stays plain code");
        // One disjoint class per interval, so every cell resolves one color.
        let tokens = code_token_spans("let s = build(Thing, true)");
        assert!(tokens.windows(2).all(|pair| pair[0].1 <= pair[1].0), "disjoint: {tokens:?}");
        assert!(
            tokens.iter().all(|(_, _, class)| class.count_ones() == 1),
            "exactly one class each: {tokens:?}"
        );
    }

    /// MD-002 (run level): an unfinished fence and unfinished inline
    /// formatting preserve every source byte; blank and whitespace-only rows
    /// inside the open fence stay exact. Streaming chunk assembly (split
    /// graphemes, completion arriving before/after final content) is owned by
    /// `native_markdown_flow`.
    #[test]
    fn md_002_unfinished_fence_and_inline_preserve_all_text() {
        let parsed = parse_part(PartKind::Prose, "~~~\nlet x = 1;\n\n       \n**still open** \n");
        let rebuilt: String = parsed
            .rows
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!parsed.truncated);
        assert_eq!(rebuilt, "~~~\nlet x = 1;\n\n       \n**still open** \n");
        // Every non-blank row under the open fence is a full-row code run: no
        // inline styling is invented from streaming leftovers.
        for row in &parsed.rows {
            assert!(row.code, "{:?}", row.text);
            if !row.text.is_empty() {
                assert_eq!(row.runs.len(), 1, "{:?}", row.text);
                assert_eq!(row.runs[0].kind, RunKind::Code);
                assert_ne!(row.runs[0].flags & CODE_BLOCK, 0);
                assert_eq!(row.runs[0].start, 0);
                assert_eq!(row.runs[0].end, row.text.len());
            }
        }
        // Unfinished inline delimiters in prose stay literal (matching the
        // existing conceal behavior): delimiters only vanish once complete.
        let prose = parse_part(PartKind::Prose, "**unfinished `tick and *star");
        let row = &prose.rows[0];
        assert!(row.runs.is_empty());
        assert_eq!(
            display_row(MarkdownMode::Rendered, &row.text, &row.runs),
            "**unfinished `tick and *star"
        );
    }

    /// F18: `LIST` is the single color-only role bit for `markup.list`
    /// (`packages/theme/src/tui/syntax.ts:61` -> `markdown.listItem`). It must
    /// stay disjoint from every other run bit so the painter can select the
    /// token unambiguously for both ordered and unordered markers.
    #[test]
    fn f18_list_role_bit_is_distinct_from_every_other_run_flag() {
        let others = [
            BOLD,
            ITALIC,
            CODE,
            CODE_BLOCK,
            HEADING,
            HEADING1,
            LINK,
            LINK_TEXT,
            QUOTE,
            RULE,
            STRIKE,
            SYN_COMMENT,
            SYN_KEYWORD,
            SYN_STRING,
            SYN_NUMBER,
            SYN_FUNCTION,
            SYN_TYPE,
            SYN_CONSTANT,
            SYN_PROPERTY,
            CHIP_ACCENT,
            CHIP_NAME,
        ];
        assert_ne!(LIST, 0);
        for other in others {
            assert_eq!(LIST & other, 0, "LIST collides with {other:#x}");
        }
        assert_eq!(LIST & SYN_MASK, 0, "a list marker is not a code token");
    }

    /// TOOL-011: the opt-in TypeScript capture set recognises `export` and
    /// `undefined`; the JSON capture set paints object keys as properties while
    /// leaving values as strings/numbers/literals. Crucially the **base**
    /// fenced-code classifier stays narrow: the TS-only spellings never leak
    /// into ordinary markdown (`typescript_token_cell_spans`'s additions are
    /// isolated from `code_token_cell_spans`). All spans stay cluster-aligned
    /// so a wrapped execute-dialog block never splits a glyph.
    #[test]
    fn execute_dialog_ts_and_json_capture_sets() {
        let line = "export let s: string = undefined";
        let ts = typescript_token_cell_spans(line);
        let ts_keywords: Vec<&str> = ts
            .iter()
            .filter(|(_, _, flags)| *flags == SYN_KEYWORD)
            .map(|(s, e, _)| &line[*s..*e])
            .collect();
        assert!(ts_keywords.contains(&"export"), "{ts_keywords:?}");
        assert!(ts_keywords.contains(&"string"), "TS type keyword: {ts_keywords:?}");
        assert!(ts.iter().any(|(_, _, flags)| *flags == SYN_CONSTANT), "undefined is a constant");

        // The base fenced-code classifier is unchanged by the execute dialog:
        // neither `export` nor `string` is a keyword there.
        let base = code_token_cell_spans(line);
        let base_keywords: Vec<&str> = base
            .iter()
            .filter(|(_, _, flags)| *flags == SYN_KEYWORD)
            .map(|(s, e, _)| &line[*s..*e])
            .collect();
        assert!(!base_keywords.contains(&"export"), "{base_keywords:?}");
        assert!(!base_keywords.contains(&"string"), "{base_keywords:?}");

        let json = json_token_cell_spans(r#"{"ok":true,"n":2}"#);
        let key = json.iter().find(|(_, _, flags)| *flags == SYN_PROPERTY).expect("JSON key is a property token");
        assert_eq!(&r#"{"ok":true,"n":2}"#[key.0..key.1], "\"ok\"");
        assert!(json.iter().any(|(_, _, flags)| *flags == SYN_CONSTANT), "true is a constant");
        assert!(json.iter().any(|(_, _, flags)| *flags == SYN_NUMBER), "2 is a number");
        assert!(json.iter().all(|(start, end, _)| start < end), "disjoint cell spans");
        assert!(ts.iter().all(|(start, end, _)| start < end), "disjoint TS cell spans");
    }
}
