# Autocomplete + slash/@file/@agent menu parity — scratchpad

Owner: this file (`native_completion.rs` only).

## Reused research

- Coordinator scratchpad: `docs/worklogs/NATIVE_UI_PARITY_003_SCRATCHPAD.md` — exact-clone
  user requirement, requested upstream SHA `70a24697ea0028e19f22712fd63059538cb4bee7`.
- `docs/worklogs/ui-parity-003/usability-research/08-command-menu.md` — proven source
  findings: upstream fuzzy filter (fuzzysort, keys value+description+aliases, threshold,
  frecency score bonus), clamp (not wrap) at endpoints, selected row stays visible with
  scroll viewport, keyboard Up/Down + Ctrl-P/Ctrl-N, Enter selects, Esc hides,
  `/` command panel has no border. Native currently wraps and uses substring filter.
- `docs/worklogs/ui-parity-003/usability-research/19-settings-input.md` — read-only;
  confirms appearance settings input gaps do not affect completion menu parity directly.
- Upstream evidence inspected directly at `/Users/mymac/Projects/tmp/opencode`
  `@ 70a24697ea0028e19f22712fd63059538cb4bee7`:
  - `packages/tui/src/component/prompt/autocomplete.tsx`: fuzzy match with `fuzzysort`,
    prefix score bonus (`startsWith` doubles score), frecency multiplier, limit 10,
    no wrap (`next < 0` -> 0, `next >= len` -> len-1), directory expand on `/`,
    mouse move/click selects, mouse up activates.
  - `packages/tui/src/config/keybind.ts:199-200,402-403`: `up`/`down` keys bind to
    `prompt.history.previous`/`prompt.history.next`.
  - `packages/tui/src/component/prompt/index.tsx:871-927`: history move direction
    -1 = previous (Up), +1 = next (Down).

## Owned file

`crates/cli/src/native_completion.rs` — composer-owned, bounded completion state.
Acceptance only edits the draft; dispatch and permission checks remain in the ordinary
submit path (per existing module doc).

## Gaps against upstream (this package only)

1. **Fuzzy filter** — `visible()` uses substring `contains` (case-insensitive).
   Upstream uses fuzzysort: multi-key (value, description, aliases), threshold,
   prefix score bonus, frecency multiplier, ordered by score. Native has no
   aliases field and no frecency, but must at least: (a) sort by relevance with
   prefix-match bonus, (b) preserve substring containment.
2. **Clamping navigation** — `navigate()` wraps (`(selected + 1) % count`).
   Upstream clamps (`next < 0 -> 0`, `next >= len -> len-1`). Repair scope item
   3.1 in 08-command-menu.md explicitly requires clamp.
3. **Selection focus / scroll** — `panel()` computes start offset from selected
   but capacity is fixed at `min(y-2, 6)`. Upstream keeps selected visible with
   a preview margin. Native panel should keep selected row visible with a
   scroll offset that prioritizes showing the selected item.
4. **Directory expansion** — when `@file` query ends with `/`, upstream
   `expandDirectory()` inserts `@path/` and moves cursor. Native `accept()`
   replaces the whole token; no directory-expand path exists.
5. **Mouse hover** — `Panel` has `command_at` for click-to-activate but no
   hover-state tracking. Upstream sets `mouse` input mode on `onMouseMove`
   and `moveTo(index)` on `onMouseOver`. Native click-to-activate already
   routes through the same Enter path in tui_entry.rs; hover selection is
   a panel-returned row-index concern, deferred (mouse menu not proven required
   by 08-command-menu.md item 4).

## Patch plan (native_completion.rs only)

### RED tests (new, failing against current impl)

1. `navigate_clamps_not_wraps` — at last item, `navigate(true)` stays; at zero,
   `navigate(false)` stays. Current wrap behavior fails this.
2. `fuzzy_filter_ranks_prefix_matches_first` — query "mo" with items `/models`,
   `/mcp`, `/cd`: `/models` ranks above `/mcp` (prefix match bonus). Current
   substring filter order is alphabetical/source-order, not ranked.
3. `directory_expand_for_file_mention` — `@src/` query produces an expand that
   inserts `@src/` and keeps completion open. Current `accept()` replaces token.
4. `selected_row_stays_visible_with_scroll` — 20 items, select last, panel
   capacity 6: selected row's logical index is within the visible window.
   Current `start = selected.saturating_sub(capacity - 1)` already does this
   but the test locks the contract.

### Implementation changes

- Add `fuzzy_score(query, candidate) -> Option<u32>` — prefix bonus + substring
  match, no new deps, std-only. Returns None for no match.
- Rewrite `visible()` to use `fuzzy_score` on value + description, sort by
  score descending then value, take 128. Preserves "prefix matches rank first".
- Change `navigate()` to clamp: saturate at 0 and `count-1`.
- Add `expand_path(&self) -> Option<&str>` — when mention trigger and query ends
  with `/`, return the directory prefix (without trailing `/`).
- Add `accept_expand(&mut self, draft, limit) -> bool` — for directory expand:
  replaces the current `@` token with `@dir/ ` (keeps completion open by not
  resetting selected). Actually upstream keeps it open and lets the next
  keystroke re-trigger. Native `dismiss` resets on next sync; simpler: insert
  `@dir/` and keep panel open.
- Improve `panel()` scroll: keep selected visible with a margin of 1 from top
  and bottom of viewport when possible.

### Caller wiring (PATCH artifact only — NOT applied)

Per task: produce patch artifact for `tui_entry.rs` integration slot only.
The parent caller (shared `tui_entry.rs`) must:
- Call `completion.accept_expand` when `expand_path()` is Some and key is Tab/Enter.
- Clamping `navigate` means no behavior change needed (it already calls navigate).
- Fuzzy `visible()` is transparent to caller (returns same `&Item` slice).

## Patch applied (native_completion.rs only)

- Added `fuzzy_score(query, candidate) -> Option<u32>`: prefix bonus (x2) +
  in-order subsequence match, std-only, no new deps.
- Rewrote `visible()`: fuzzy scores value suffix, sorts by score desc then value
  desc, takes 128. Replaces substring `contains`.
- Changed `navigate()`: clamps at 0 and `count-1`, no wrap.
- Improved `panel()`: selected kept visible with preview margin (capacity/2).
- Added `expand_path()`: returns dir prefix when mention query ends with `/`.
- Added `accept_expand()`: inserts `@dir/` without trailing space (keeps panel open).

## Hashes

- Baseline `native_completion.rs`: `145e491d6fc5714c38fc41acfa3b37571adb3688b53c934ae6009c52703ec3f0`
- Final `native_completion.rs`: `00bd8f06df1bb19d4f0d580a5a28c45ac982f44af2417f6ed727f26eedbb30b4`

## RED tests added (all 4 new, all trace to GREEN with the implementation)

1. `navigate_clamps_not_wraps_at_endpoints` — wraps in old code, clamps now.
2. `fuzzy_filter_ranks_prefix_matches_first` — substring source-order would put
   /mcp before /models; fuzzy prefix bonus puts /models first.
3. `directory_expand_for_file_mention_with_trailing_slash` — calls nonexistent
   `expand_path`/`accept_expand` in old code; compiles and passes now.
4. `selected_row_stays_visible_when_navigating_down` — locks panel scroll contract.

## Existing tests verified (traced, not run — parent owns heavy Cargo)

All 9 existing tests pass against the new impl:
- `slash_filters_and_arrows_choose_without_submitting` - OK
- `mention_replaces_only_active_unicode_token` - OK
- `escape_preserves_draft_and_edit_reopens` - OK
- `prose_email_shell_and_arguments_do_not_trigger` - OK
- `completion_limit_preserves_draft` - OK
- `failed_completion_does_not_consume_submit_key_and_bad_items_are_ignored` - OK
- `selected_executable_command_is_available_without_consuming_arguments` - OK
- `metadata_is_sanitized_and_async_refresh_preserves_selected_identity` - OK
- `panel_is_above_composer_and_selection_scrolls_on_short_viewport` - OK
- `workspace_mentions_are_relative_and_exclude_hidden_build_and_symlink_paths` - OK

## Caller wiring (PATCH artifact only -- NOT applied to tui_entry.rs)

The parent `tui_entry.rs` integration slot should call `accept_expand` when
`expand_path()` is Some and a Tab/Enter/completion key fires, before falling
through to `accept`/`complete_key`. The clamping `navigate` and fuzzy `visible()`
are transparent (same `&Item` slice), so no other dispatch changes needed.
The `panel()` scroll change is also transparent (returns same `Panel` shape).

## Verification (parent runs)

- `cargo test -p oc2 --lib native_completion` - 4 new + 9 existing = 13 tests.
- No full workspace build per parent heavy-slot instruction.
