#![forbid(unsafe_code)]
//! CP-33 / CP-34 / CP-35 prompt-ownership behaviors.
//!
//! The live TUI loop in `tui_entry.rs` historically kept the composer draft as
//! a bare trio (`draft: String`, `draft_cursor: usize`, `draft_parts:
//! Vec<PastedText>`). That trio cannot carry tracked file/agent/skill mentions,
//! so edits could only re-derive folded-paste anchors via the free
//! `reconcile_parts` helper and `TrackedPrompt::realign()` never ran on the real
//! live mutations. This module promotes [`TrackedDraft`] — which owns text +
//! cursor + a full [`TrackedPrompt`] (files, agents, skills and folded pastes) —
//! to the live draft owner. Every live text mutation is routed through
//! [`LiveDraft`], so [`TrackedDraft::realign_after_edit`] re-anchors every
//! tracked part and the mention/fold anchors follow edits exactly like upstream
//! `syncExtmarksWithPromptParts`.
//!
//! The bare trio stays as a synchronized *mirror* consumed by the renderer and
//! the many read-only helpers. `load` deliberately preserves the owner's
//! files/agents/skills across an edit: [`TrackedPrompt::realign`] is the single
//! place that decides which mentioned parts survive (re-anchored, reordered or
//! dropped), while a wholesale [`LiveDraft::replace`] starts a fresh owner.
//!
//! Upstream: selected OpenCode `450e7b92412c780a7b5a75226bb8d49aaca24e22`,
//! `packages/tui/src/component/prompt/index.tsx` (`submit`, `clearPrompt`,
//! `syncExtmarksWithPromptParts`), `packages/tui/src/prompt/mention.ts`.

use crate::native_composer::SubmitPlan;
use crate::native_paste::{
    should_retain_cleared_draft, DraftEntry, HistoryEntry, PastedText, PromptHistory, PromptMode,
    TrackedDraft,
};

/// CP-33(a): the submit-context prompt mode is derived exactly from the draft's
/// leading `!` (upstream shell entry, `index.tsx:1136-1139`).
#[must_use]
pub(crate) fn submit_mode(draft: &str) -> PromptMode {
    if draft.starts_with('!') {
        PromptMode::Shell
    } else {
        PromptMode::Normal
    }
}

/// CP-33(b): whether a blank-Enter promotion must first commit the currently
/// staged agent/model before a queued prompt is promoted to steer delivery
/// (`native_composer::SubmitPlan::BlankPromotion`, `index.tsx:1124-1127,1365-1373`).
#[must_use]
pub(crate) fn promotion_commits_selection(plan: &SubmitPlan) -> bool {
    matches!(plan, SubmitPlan::BlankPromotion { commit_selection: true, .. })
}

/// CP-34: retain a cleared, significant draft in prompt history *before* the
/// live buffer is emptied (`index.tsx:1526-1538`). The entry carries text,
/// cursor, mode and folded parts so a later Up history walk restores all four.
/// `files`/`agents` are the owner's real tracked-part counts: upstream retains
/// on **any** tracked part, not just folded pastes.
///
/// Returns `true` when an entry was appended.
pub(crate) fn retain_cleared_draft(
    history: &mut PromptHistory,
    text: &str,
    cursor: usize,
    mode: PromptMode,
    parts: &[PastedText],
    files: usize,
    agents: usize,
) -> bool {
    if text.is_empty() || !should_retain_cleared_draft(text, parts.len(), files, agents) {
        return false;
    }
    history.append(HistoryEntry {
        prompt: DraftEntry {
            text: text.to_owned(),
            cursor,
            mode,
            parts: parts.to_vec(),
        },
    });
    true
}

/// The authoritative live owner of the composer draft (CP-35).
///
/// [`TrackedDraft`] carries the visible text, the byte cursor and a full
/// [`TrackedPrompt`] whose tracked parts include files, agents, skills and
/// folded pastes. `tui_entry.rs` keeps the bare `draft`/`draft_cursor`/
/// `draft_parts` trio as a synchronized mirror consumed by the renderer and
/// read-only helpers; every live text mutation is routed through this owner so
/// `realign_after_edit()` re-anchors the tracked parts.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct LiveDraft {
    owner: TrackedDraft,
}

impl LiveDraft {
    pub(crate) fn new() -> Self {
        Self {
            owner: TrackedDraft::default(),
        }
    }

    /// Refresh text/cursor/folded-pastes from the mirror immediately before an
    /// edit. The owner's tracked files/agents/skills are deliberately *kept*:
    /// [`TrackedPrompt::realign`] is the single authority that re-anchors or
    /// drops them against the current text. Only text, cursor and folded pastes
    /// are re-read from the mirror.
    fn load(&mut self, text: &str, cursor: usize, pasted: Vec<PastedText>) {
        let mut cursor = cursor.min(text.len());
        while cursor > 0 && !text.is_char_boundary(cursor) {
            cursor -= 1;
        }
        self.owner.text = text.to_owned();
        self.owner.cursor = cursor;
        self.owner.parts.text = text.to_owned();
        self.owner.parts.pasted = pasted;
    }

    /// Write the owned text/cursor/folded-pastes back into the mirror. The
    /// tracked files/agents/skills stay owned here and are never exported to
    /// the bare trio.
    fn store(&self, text: &mut String, cursor: &mut usize, pasted: &mut Vec<PastedText>) {
        *text = self.owner.text.clone();
        *cursor = self.owner.cursor;
        *pasted = self.owner.parts.pasted.clone();
    }

    /// Insert `insert` at the live caret through the tracked owner so every
    /// tracked part follows the edit and `realign_after_edit()` runs.
    pub(crate) fn insert_str(
        &mut self,
        text: &mut String,
        cursor: &mut usize,
        pasted: &mut Vec<PastedText>,
        insert: &str,
    ) -> bool {
        self.load(text, *cursor, std::mem::take(pasted));
        let at = self.owner.cursor;
        if !self.owner.insert_text(at, insert) {
            // Restore the folded parts into the mirror on a rejected edit.
            *pasted = self.owner.parts.pasted.clone();
            return false;
        }
        self.owner.realign_after_edit();
        self.store(text, cursor, pasted);
        true
    }

    /// Insert one character through the tracked owner.
    pub(crate) fn insert_char(
        &mut self,
        text: &mut String,
        cursor: &mut usize,
        pasted: &mut Vec<PastedText>,
        ch: char,
    ) -> bool {
        let mut buf = [0u8; 4];
        let encoded = ch.encode_utf8(&mut buf);
        self.insert_str(text, cursor, pasted, encoded)
    }

    /// Delete `[start, end)` through the tracked owner. Mentioned parts are
    /// re-anchored/dropped by [`TrackedDraft::delete_range`] and every part is
    /// realigned. Returns `false` (with no change) on a non-boundary range.
    pub(crate) fn delete_range(
        &mut self,
        text: &mut String,
        cursor: &mut usize,
        pasted: &mut Vec<PastedText>,
        start: usize,
        end: usize,
    ) -> bool {
        self.load(text, *cursor, std::mem::take(pasted));
        if !self.owner.delete_range(start, end) {
            *pasted = self.owner.parts.pasted.clone();
            return false;
        }
        self.owner.realign_after_edit();
        self.store(text, cursor, pasted);
        true
    }

    /// Set the caret explicitly. Backspace lands at the deletion start (the
    /// default from `delete_range`), but leaving shell mode removes the leading
    /// `!` and shifts the caret left by one instead.
    pub(crate) fn set_cursor(&mut self, cursor: &mut usize, position: usize) {
        let mut pos = position.min(self.owner.text.len());
        while pos > 0 && !self.owner.text.is_char_boundary(pos) {
            pos -= 1;
        }
        self.owner.cursor = pos;
        *cursor = pos;
    }

    /// Wholesale replacement (tab switch, stash/prompt restore, session bind,
    /// submit/queue clear). A new draft starts with fresh tracked parts; only
    /// the supplied folded pastes are carried. The caret is clamped to a
    /// character boundary exactly as `replace_draft_with_cursor` did.
    pub(crate) fn replace(
        &mut self,
        text: &mut String,
        cursor: &mut usize,
        pasted: &mut Vec<PastedText>,
        replacement: String,
        position: usize,
        parts: Vec<PastedText>,
    ) {
        let mut owner = TrackedDraft::new(replacement);
        let mut pos = position.min(owner.text.len());
        while pos > 0 && !owner.text.is_char_boundary(pos) {
            pos -= 1;
        }
        owner.cursor = pos;
        owner.parts.pasted = parts;
        owner.realign_after_edit();
        self.owner = owner;
        self.store(text, cursor, pasted);
    }

    /// Clear the live owner and the mirror. Callers retain a significant draft
    /// in history first (CP-34).
    pub(crate) fn clear(
        &mut self,
        text: &mut String,
        cursor: &mut usize,
        pasted: &mut Vec<PastedText>,
    ) {
        self.owner = TrackedDraft::default();
        self.store(text, cursor, pasted);
    }

    /// CP-34 live clear path: retain a significant draft (carrying its real
    /// tracked files/agents/pastes) in history BEFORE emptying the buffer.
    pub(crate) fn clear_with_retain(
        &mut self,
        text: &mut String,
        cursor: &mut usize,
        pasted: &mut Vec<PastedText>,
        history: &mut PromptHistory,
        mode: PromptMode,
    ) -> bool {
        self.load(text, *cursor, std::mem::take(pasted));
        let retained = retain_cleared_draft(
            history,
            &self.owner.text,
            self.owner.cursor,
            mode,
            &self.owner.parts.pasted,
            self.owner.parts.files.len(),
            self.owner.parts.agents.len(),
        );
        self.clear(text, cursor, pasted);
        retained
    }

    /// A walked history entry becomes the live draft through the owning
    /// `TrackedDraft`, so folded parts keep their anchors. A shell-mode entry
    /// whose text lost its leading `!` re-adds it through the tracked insert
    /// path so the caret and folded-paste anchors shift together and realign()
    /// runs here too.
    pub(crate) fn restore_history(
        &mut self,
        text: &mut String,
        cursor: &mut usize,
        pasted: &mut Vec<PastedText>,
        restored_text: &str,
        restored_cursor: usize,
        parts: Vec<PastedText>,
        mode: PromptMode,
    ) {
        let mut owner = TrackedDraft::new(restored_text.to_owned());
        owner.parts.pasted = parts;
        let mut pos = restored_cursor.min(owner.text.len());
        if mode == PromptMode::Shell && !owner.text.starts_with('!') {
            owner.insert_text(0, "!");
            pos = pos.saturating_add(1);
        }
        owner.cursor = pos;
        owner.realign_after_edit();
        self.owner = owner;
        self.store(text, cursor, pasted);
    }

    /// Per-frame safety net: re-anchor tracked parts against the current mirror
    /// text, KEEPING files/agents/skills (a fresh `TrackedDraft::new` would
    /// discard them). This is the seam the previous W18 shim could not cover.
    pub(crate) fn realign(
        &mut self,
        text: &mut String,
        cursor: &mut usize,
        pasted: &mut Vec<PastedText>,
    ) {
        self.load(text, *cursor, std::mem::take(pasted));
        self.owner.realign_after_edit();
        self.store(text, cursor, pasted);
    }

    /// Seed/inspect the tracked parts from tests exercising the production
    /// `LiveDraft` methods (the live loop itself seeds only folded pastes).
    #[cfg(test)]
    pub(crate) fn owner_mut(&mut self) -> &mut TrackedDraft {
        &mut self.owner
    }

    #[cfg(test)]
    pub(crate) fn owner(&self) -> &TrackedDraft {
        &self.owner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_composer::{plan_submit, Delivery, QueueRejection, SubmitContext};
    use crate::native_paste::{FilePart, LabelPart, Mention};

    fn fold(text: &str, placeholder: &str, start: usize, end: usize) -> PastedText {
        PastedText {
            text: text.to_owned(),
            placeholder: placeholder.to_owned(),
            start,
            end,
        }
    }

    fn mention(text: &str, start: usize) -> Mention {
        Mention {
            text: text.to_owned(),
            start,
            end: start + text.len(),
        }
    }

    #[test]
    fn cp33_prompt_mode_follows_the_shell_bang() {
        assert_eq!(submit_mode("!ls -la"), PromptMode::Shell);
        assert_eq!(submit_mode("!"), PromptMode::Shell);
        assert_eq!(submit_mode("hello"), PromptMode::Normal);
        assert_eq!(submit_mode(""), PromptMode::Normal);
    }

    #[test]
    fn cp33_shell_draft_is_rejected_by_the_submit_planner() {
        let ctx = SubmitContext {
            mode: submit_mode("!ls"),
            ..SubmitContext::default()
        };
        assert_eq!(
            plan_submit("!ls", Delivery::Queue, ctx),
            SubmitPlan::Rejected(QueueRejection::ShellMode)
        );
        let ctx = SubmitContext {
            mode: submit_mode("hello"),
            ..SubmitContext::default()
        };
        assert_eq!(plan_submit("hello", Delivery::Queue, ctx), SubmitPlan::Queue);
    }

    #[test]
    fn cp33_promotion_commit_selection_decision() {
        let commit = SubmitPlan::BlankPromotion {
            queued: true,
            commit_selection: true,
        };
        let no_commit = SubmitPlan::BlankPromotion {
            queued: false,
            commit_selection: false,
        };
        assert!(promotion_commits_selection(&commit));
        assert!(!promotion_commits_selection(&no_commit));
        assert!(!promotion_commits_selection(&SubmitPlan::Steer));
        assert!(!promotion_commits_selection(&SubmitPlan::Queue));
        let plan = plan_submit(
            "",
            Delivery::Steer,
            SubmitContext {
                queued: 1,
                ..SubmitContext::default()
            },
        );
        assert!(promotion_commits_selection(&plan));
    }

    #[test]
    fn cp34_cleared_draft_is_retained_with_mode_and_parts() {
        let mut history = PromptHistory::new();
        let parts = vec![fold("a long paste", "[P]", 0, 3)];
        assert!(retain_cleared_draft(
            &mut history,
            "[P] tail",
            8,
            PromptMode::Shell,
            &parts,
            0,
            0,
        ));
        assert_eq!(history.entries().len(), 1);
        let entry = &history.entries()[0].prompt;
        assert_eq!(entry.text, "[P] tail");
        assert_eq!(entry.cursor, 8);
        assert_eq!(entry.mode, PromptMode::Shell);
        assert_eq!(entry.parts, parts);
    }

    /// Upstream retains on ANY tracked part. The old candidate hard-coded
    /// files/agents to `0`, so a short draft whose only significance was a
    /// file/agent mention was never retained. This pins the real counts.
    #[test]
    fn cp34_short_plain_draft_is_not_retained_but_tracked_parts_are() {
        let mut history = PromptHistory::new();
        assert!(!retain_cleared_draft(
            &mut history,
            "hi",
            2,
            PromptMode::Normal,
            &[],
            0,
            0,
        ));
        assert!(!retain_cleared_draft(
            &mut history,
            "",
            0,
            PromptMode::Normal,
            &[],
            0,
            0,
        ));
        assert!(history.entries().is_empty());
        assert!(retain_cleared_draft(
            &mut history,
            "[P]",
            3,
            PromptMode::Normal,
            &[fold("paste", "[P]", 0, 3)],
            0,
            0,
        ));
        assert!(retain_cleared_draft(
            &mut history,
            "@f",
            2,
            PromptMode::Normal,
            &[],
            1,
            0,
        ));
        assert!(retain_cleared_draft(
            &mut history,
            "@a",
            2,
            PromptMode::Normal,
            &[],
            0,
            1,
        ));
        assert_eq!(history.entries().len(), 3);
    }

    /// Drives the exact `clear_with_retain` production method the Ctrl+C arm
    /// calls: a short draft with a tracked folded paste is retained and the
    /// live buffer is emptied.
    #[test]
    fn cp34_clear_with_retain_uses_the_live_owner() {
        let mut history = PromptHistory::new();
        let mut text = "[P]".to_owned();
        let mut cursor = 3;
        let mut parts = vec![fold("paste", "[P]", 0, 3)];
        let mut live = LiveDraft::new();
        let mode = submit_mode(&text);
        assert!(live.clear_with_retain(
            &mut text,
            &mut cursor,
            &mut parts,
            &mut history,
            mode,
        ));
        assert!(text.is_empty());
        assert_eq!(cursor, 0);
        assert!(parts.is_empty());
        assert_eq!(history.entries().len(), 1);
        assert_eq!(history.entries()[0].prompt.text, "[P]");
        assert_eq!(history.entries()[0].prompt.parts.len(), 1);
    }

    #[test]
    fn cp35_insert_reanchors_a_folded_paste() {
        let part = fold("full paste", "[P]", 6, 9);
        let mut text = "hello [P] world".to_owned();
        let mut cursor = 6;
        let mut parts = vec![part];
        let mut live = LiveDraft::new();
        live.insert_char(&mut text, &mut cursor, &mut parts, 'X');
        assert_eq!(text, "hello X[P] world");
        assert_eq!(cursor, 7);
        assert_eq!(parts.len(), 1);
        assert_eq!((parts[0].start, parts[0].end), (7, 10));
    }

    #[test]
    fn cp35_delete_shifts_later_folded_pastes_and_drops_overlaps() {
        let mut text = "hello [P] world".to_owned();
        let mut cursor = 9;
        let mut parts = vec![fold("full paste", "[P]", 6, 9)];
        let mut live = LiveDraft::new();
        assert!(live.delete_range(&mut text, &mut cursor, &mut parts, 0, 6));
        assert_eq!(text, "[P] world");
        assert_eq!(cursor, 0);
        assert_eq!(parts.len(), 1);
        assert_eq!((parts[0].start, parts[0].end), (0, 3));

        let mut text = "hello [P] world".to_owned();
        let mut cursor = 9;
        let mut parts = vec![fold("full paste", "[P]", 6, 9)];
        assert!(live.delete_range(&mut text, &mut cursor, &mut parts, 6, 9));
        assert_eq!(text, "hello  world");
        assert!(parts.is_empty());
    }

    #[test]
    fn cp35_delete_rejects_a_non_boundary_range_without_change() {
        let mut text = "é[P]".to_owned(); // 'é' is two bytes; 1 is not a boundary
        let mut cursor = 4;
        let mut parts = vec![fold("paste", "[P]", 2, 5)];
        let mut live = LiveDraft::new();
        assert!(!live.delete_range(&mut text, &mut cursor, &mut parts, 1, 2));
        assert_eq!(text, "é[P]");
        assert_eq!(cursor, 4);
        assert_eq!(parts.len(), 1);
    }

    /// CP-35 core: tracked file/agent/skill parts are *owned* by the live
    /// owner and survive insert/delete edits with their mention ranges
    /// realigned, through the same production methods the live loop calls.
    #[test]
    fn cp35_live_owner_keeps_files_agents_skills_across_edits() {
        let base = "@src/a @agent/x @skill/y";
        let mut text = base.to_owned();
        let mut cursor = 0; // insert at the start, before every mention
        let mut parts: Vec<PastedText> = Vec::new();
        let mut live = LiveDraft::new();

        live.owner_mut().parts.files.push(FilePart {
            uri: "src/a".to_owned(),
            name: None,
            mention: Some(mention("@src/a", 0)),
        });
        live.owner_mut().parts.agents.push(LabelPart {
            id: "agent/x".to_owned(),
            mention: Some(mention("@agent/x", 7)),
        });
        live.owner_mut().parts.skills.push(LabelPart {
            id: "skill/y".to_owned(),
            mention: Some(mention("@skill/y", 16)),
        });
        live.owner_mut().parts.text = base.to_owned();

        // An insert before all mentions shifts and preserves all three kinds.
        live.insert_char(&mut text, &mut cursor, &mut parts, 'X');
        assert!(text.starts_with("X@src/a"));
        assert_eq!(live.owner().parts.files.len(), 1);
        assert_eq!(live.owner().parts.agents.len(), 1);
        assert_eq!(live.owner().parts.skills.len(), 1);
        assert_eq!(live.owner().parts.files[0].mention.as_ref().unwrap().start, 1);
        assert_eq!(live.owner().parts.agents[0].mention.as_ref().unwrap().start, 8);
        assert_eq!(live.owner().parts.skills[0].mention.as_ref().unwrap().start, 17);

        // A later delete shifts them back; all three still survive.
        assert!(live.delete_range(&mut text, &mut cursor, &mut parts, 0, 1));
        assert_eq!(text, base);
        assert_eq!(live.owner().parts.files.len(), 1);
        assert_eq!(live.owner().parts.agents.len(), 1);
        assert_eq!(live.owner().parts.skills.len(), 1);
        assert_eq!(live.owner().parts.files[0].mention.as_ref().unwrap().start, 0);
        assert_eq!(live.owner().parts.agents[0].mention.as_ref().unwrap().start, 7);
        assert_eq!(live.owner().parts.skills[0].mention.as_ref().unwrap().start, 16);
    }

    /// The per-frame `realign` production path must NOT discard tracked parts
    /// when another code path replaced the mirror text (the previous
    /// `TrackedDraft::new` shim did exactly that).
    #[test]
    fn cp35_realign_preserves_tracked_parts_across_mirror_divergence() {
        let mut text = "@src/a work".to_owned();
        let mut cursor = text.len();
        let mut parts: Vec<PastedText> = Vec::new();
        let mut live = LiveDraft::new();
        live.owner_mut().parts.text = text.clone();
        live.owner_mut().parts.files.push(FilePart {
            uri: "src/a".to_owned(),
            name: None,
            mention: Some(mention("@src/a", 0)),
        });

        // Simulate a mutation that reached the mirror without the owner.
        text.insert_str(0, "X");
        cursor += 1;
        live.realign(&mut text, &mut cursor, &mut parts);

        assert_eq!(live.owner().parts.files.len(), 1);
        assert_eq!(live.owner().parts.files[0].mention.as_ref().unwrap().start, 1);
        assert_eq!(text, "X@src/a work");
    }

    /// A realistic typed-then-backspace sequence keeps a tracked mention.
    #[test]
    fn cp35_typed_insert_then_backspace_preserves_mentions() {
        let mut text = "@agent/x".to_owned();
        let mut cursor = text.len();
        let mut parts: Vec<PastedText> = Vec::new();
        let mut live = LiveDraft::new();
        live.owner_mut().parts.text = text.clone();
        live.owner_mut().parts.agents.push(LabelPart {
            id: "agent/x".to_owned(),
            mention: Some(mention("@agent/x", 0)),
        });

        live.insert_char(&mut text, &mut cursor, &mut parts, '!');
        assert_eq!(text, "@agent/x!");
        assert_eq!(live.owner().parts.agents.len(), 1);

        let previous = text[..cursor].char_indices().next_back().map_or(0, |(i, _)| i);
        assert!(live.delete_range(&mut text, &mut cursor, &mut parts, previous, cursor));
        assert_eq!(text, "@agent/x");
        assert_eq!(live.owner().parts.agents.len(), 1);
        assert_eq!(live.owner().parts.agents[0].mention.as_ref().unwrap().start, 0);
    }

    #[test]
    fn cp35_history_restore_keeps_folded_parts() {
        let pasted = vec![fold("full paste", "[P]", 4, 7)];
        let mut text = "stale".to_owned();
        let mut cursor = 0;
        let mut parts = Vec::new();
        let mut live = LiveDraft::new();
        live.restore_history(
            &mut text,
            &mut cursor,
            &mut parts,
            "cmd [P] tail",
            12,
            pasted,
            PromptMode::Normal,
        );
        assert_eq!(text, "cmd [P] tail");
        assert_eq!(cursor, 12);
        assert_eq!(parts.len(), 1);
        assert_eq!((parts[0].start, parts[0].end), (4, 7));
    }

    #[test]
    fn cp35_shell_restore_readds_bang_and_shifts_parts() {
        let pasted = vec![fold("full paste", "[P]", 0, 3)];
        let mut text = "stale".to_owned();
        let mut cursor = 0;
        let mut parts = Vec::new();
        let mut live = LiveDraft::new();
        live.restore_history(
            &mut text,
            &mut cursor,
            &mut parts,
            "[P] tail",
            8,
            pasted,
            PromptMode::Shell,
        );
        assert_eq!(text, "![P] tail");
        assert_eq!(cursor, 9);
        assert_eq!(parts.len(), 1);
        assert_eq!((parts[0].start, parts[0].end), (1, 4));
    }

    #[test]
    fn cp35_replace_resets_parts_and_realigns() {
        let mut text = "@src/a work".to_owned();
        let mut cursor = 11;
        let mut parts = Vec::new();
        let mut live = LiveDraft::new();
        live.owner_mut().parts.text = text.clone();
        live.owner_mut().parts.files.push(FilePart {
            uri: "src/a".to_owned(),
            name: None,
            mention: Some(mention("@src/a", 0)),
        });

        let pasted = vec![fold("paste", "[P]", 2, 5)];
        live.replace(&mut text, &mut cursor, &mut parts, "cmd [P]".to_owned(), 3, pasted);
        assert_eq!(text, "cmd [P]");
        assert_eq!(cursor, 3);
        // Wholesale replacement starts a fresh tracked prompt: old file
        // mentions are gone, only the supplied folded parts are carried.
        assert!(live.owner().parts.files.is_empty());
        assert_eq!(parts.len(), 1);
    }

    /// CP-34: a SHORT draft is still worth retaining when its only significance
    /// is a tracked file attachment. This pins the real tracked-part count that
    /// the old candidate hard-coded to zero, via the same production
    /// `clear_with_retain` method the live Ctrl+C/Esc arms call.
    #[test]
    fn cp34_clear_with_retain_keeps_a_short_draft_with_a_tracked_file() {
        let mut history = PromptHistory::new();
        let mut text = "@f".to_owned();
        let mut cursor = text.len();
        let mut parts: Vec<PastedText> = Vec::new();
        let mut live = LiveDraft::new();
        live.owner_mut().parts.text = text.clone();
        live.owner_mut().parts.files.push(FilePart {
            uri: "f".to_owned(),
            name: None,
            mention: Some(mention("@f", 0)),
        });

        let mode = submit_mode(&text);
        assert_eq!(mode, PromptMode::Normal);
        assert!(live.clear_with_retain(
            &mut text,
            &mut cursor,
            &mut parts,
            &mut history,
            mode,
        ));
        assert!(text.is_empty());
        assert_eq!(cursor, 0);
        assert_eq!(history.entries().len(), 1);
        let entry = &history.entries()[0].prompt;
        assert_eq!(entry.text, "@f");
        assert_eq!(entry.cursor, 2);
        assert_eq!(entry.mode, PromptMode::Normal);
    }

    /// CP-34: a short, plain, untracked draft is cleared but NOT retained, so
    /// the history walk is not polluted by insignificant clears.
    #[test]
    fn cp34_clear_with_retain_discards_a_short_plain_draft() {
        let mut history = PromptHistory::new();
        let mut text = "hi".to_owned();
        let mut cursor = text.len();
        let mut parts: Vec<PastedText> = Vec::new();
        let mut live = LiveDraft::new();

        assert!(!live.clear_with_retain(
            &mut text,
            &mut cursor,
            &mut parts,
            &mut history,
            submit_mode(&text),
        ));
        assert!(text.is_empty());
        assert_eq!(cursor, 0);
        assert!(history.entries().is_empty());
    }

    /// CP-34: a long plain draft (no tracked parts) still clears through the
    /// live owner and is retained in history via the char-count threshold
    /// (`index.tsx:1526-1538`), with its cursor and mode carried intact. This
    /// complements the folded-paste and tracked-part retention tests above.
    #[test]
    fn cp34_prompt_long_clear_is_retained_via_live_owner() {
        let mut history = PromptHistory::new();
        let long = "this is a sufficiently long plain draft for retention";
        let mut text = long.to_owned();
        let mut cursor = text.len();
        let mut parts: Vec<PastedText> = Vec::new();
        let mut live = LiveDraft::new();
        assert_eq!(submit_mode(&long), PromptMode::Normal);
        assert!(live.clear_with_retain(
            &mut text,
            &mut cursor,
            &mut parts,
            &mut history,
            submit_mode(&long),
        ));
        assert!(text.is_empty());
        assert_eq!(cursor, 0);
        assert_eq!(history.entries().len(), 1);
        let entry = &history.entries()[0].prompt;
        assert_eq!(entry.text, long);
        assert_eq!(entry.cursor, long.len());
        assert_eq!(entry.mode, PromptMode::Normal);
        assert!(entry.parts.is_empty());
    }

    /// CP-35: entering and leaving shell mode are live mutations too. Both must
    /// route through the owning `TrackedDraft` so a tracked mention shifts with
    /// the leading `!` and survives on both sides of the transition.
    #[test]
    fn cp35_shell_entry_and_exit_shift_a_tracked_mention() {
        let mut text = "@agent/x".to_owned();
        let mut cursor = 0;
        let mut parts: Vec<PastedText> = Vec::new();
        let mut live = LiveDraft::new();
        live.owner_mut().parts.text = text.clone();
        live.owner_mut().parts.agents.push(LabelPart {
            id: "agent/x".to_owned(),
            mention: Some(mention("@agent/x", 0)),
        });

        // Entering shell mode inserts the leading `!` through the owner.
        assert!(live.insert_str(&mut text, &mut cursor, &mut parts, "!"));
        assert_eq!(text, "!@agent/x");
        assert_eq!(cursor, 1);
        assert_eq!(live.owner().parts.agents.len(), 1);
        assert_eq!(live.owner().parts.agents[0].mention.as_ref().unwrap().start, 1);

        // Leaving it deletes the same byte through the owner; the mention and
        // caret shift back together.
        let shifted = cursor.saturating_sub(1);
        assert!(live.delete_range(&mut text, &mut cursor, &mut parts, 0, 1));
        live.set_cursor(&mut cursor, shifted);
        assert_eq!(text, "@agent/x");
        assert_eq!(cursor, 0);
        assert_eq!(live.owner().parts.agents.len(), 1);
        assert_eq!(live.owner().parts.agents[0].mention.as_ref().unwrap().start, 0);
    }

    /// CP-34: an empty draft is never worth retaining, even when tracked parts
    /// and a shell mode are supplied. This pins the `text.is_empty()` guard at
    /// the top of `retain_cleared_draft` so an empty shell/paste clear cannot
    /// pollute the history walk the Ctrl+C/Esc arms feed.
    #[test]
    fn cp34_empty_draft_is_never_retained_even_with_tracked_parts() {
        let mut history = PromptHistory::new();
        assert!(!retain_cleared_draft(
            &mut history,
            "",
            0,
            PromptMode::Shell,
            &[fold("paste", "[P]", 0, 3)],
            1,
            1,
        ));
        assert!(history.entries().is_empty());
    }

    /// CP-35: a wholesale `clear` (tab close, new tab, stash push) resets both
    /// the mirror and the authoritative owner, so no tracked file/agent/skill
    /// part leaks into the next draft that reuses this live owner.
    #[test]
    fn cp35_clear_resets_the_owner_and_the_mirror() {
        let mut text = "@src/a work".to_owned();
        let mut cursor = text.len();
        let mut parts: Vec<PastedText> = Vec::new();
        let mut live = LiveDraft::new();
        live.owner_mut().parts.text = text.clone();
        live.owner_mut().parts.files.push(FilePart {
            uri: "src/a".to_owned(),
            name: None,
            mention: Some(mention("@src/a", 0)),
        });
        live.owner_mut().parts.agents.push(LabelPart {
            id: "agent/x".to_owned(),
            mention: Some(mention("@agent/x", 7)),
        });

        live.clear(&mut text, &mut cursor, &mut parts);

        assert!(text.is_empty());
        assert_eq!(cursor, 0);
        assert!(parts.is_empty());
        assert!(live.owner().parts.files.is_empty());
        assert!(live.owner().parts.agents.is_empty());
        assert!(live.owner().parts.skills.is_empty());
    }

    /// CP-35: a multi-byte insert shifts a tracked folded paste by its UTF-8
    /// byte width, not by a character count (`index.tsx:809-878`). This pins
    /// the byte-offset invariant the live owner relies on across edits.
    #[test]
    fn cp35_multibyte_insert_shifts_folded_paste_by_byte_width() {
        // "café " is six bytes ('é' is two); the placeholder sits at 6..9.
        let mut text = "café [P]".to_owned();
        let mut cursor = 6;
        let mut pasted = vec![fold("paste", "[P]", 6, 9)];
        let mut live = LiveDraft::new();

        // '🦀' is four UTF-8 bytes, so the part advances 6 -> 10, not 6 -> 7.
        assert!(live.insert_char(&mut text, &mut cursor, &mut pasted, '🦀'));
        assert_eq!(text, "café 🦀[P]");
        assert_eq!(cursor, 10);
        assert_eq!(pasted.len(), 1);
        assert_eq!((pasted[0].start, pasted[0].end), (10, 13));
    }

    /// CP-34 end-to-end: a significant shell draft cleared through the exact
    /// production `clear_with_retain` path is carried to history with its mode,
    /// cursor and folded parts, then restored byte-identically through the
    /// exact production `restore_history` path (which keeps the leading `!`
    /// and the folded-paste anchors together).
    #[test]
    fn cp34_shell_draft_clear_then_history_restore_round_trip() {
        let mut history = PromptHistory::new();
        let mut text = "!cmd [P] tail".to_owned();
        let mut cursor = text.len();
        let mut pasted = vec![fold("full paste", "[P]", 5, 8)];
        let mut live = LiveDraft::new();

        assert_eq!(submit_mode(&text), PromptMode::Shell);
        assert!(live.clear_with_retain(
            &mut text,
            &mut cursor,
            &mut pasted,
            &mut history,
            PromptMode::Shell,
        ));
        assert!(text.is_empty());
        assert_eq!(cursor, 0);
        assert!(pasted.is_empty());
        assert_eq!(history.entries().len(), 1);

        let entry = history.entries()[0].prompt.clone();
        let mut restored_text = String::new();
        let mut restored_cursor = 0;
        let mut restored_parts: Vec<PastedText> = Vec::new();
        live.restore_history(
            &mut restored_text,
            &mut restored_cursor,
            &mut restored_parts,
            &entry.text,
            entry.cursor,
            entry.parts,
            entry.mode,
        );
        assert_eq!(restored_text, "!cmd [P] tail");
        assert_eq!(restored_cursor, 13);
        assert_eq!(restored_parts.len(), 1);
        assert_eq!((restored_parts[0].start, restored_parts[0].end), (5, 8));
    }

    /// CP-35 acceptance (C13): expanding a folded paste shifts a later
    /// file mention by the paste's full byte width, and the folded part is
    /// consumed. This drives the production `TrackedPrompt::expand_pasted`
    /// path that the live owner's tracked parts feed into on submit.
    #[test]
    fn cp35_expanded_paste_shifts_a_later_tracked_mention() {
        let mut prompt = crate::native_paste::TrackedPrompt::new("[P] @src/a".to_owned());
        prompt.pasted = vec![fold("full pasted text", "[P]", 0, 3)];
        prompt.files.push(FilePart {
            uri: "src/a".to_owned(),
            name: None,
            mention: Some(mention("@src/a", 4)),
        });

        assert!(prompt.expand_pasted());
        // "[P]" (3 bytes) is replaced by "full pasted text" (16 bytes):
        // delta +13, so the mention at 4..10 shifts to 17..23.
        assert!(prompt.pasted.is_empty());
        assert_eq!(prompt.files.len(), 1);
        let tracked = prompt.files[0].mention.as_ref().expect("mention survives expansion");
        assert_eq!((tracked.start, tracked.end), (17, 23));
    }

    /// CP-34 acceptance (C13/C14): switching tabs replaces the live draft
    /// wholesale through the owner, so the visible text and caret belong to
    /// the newly focused tab and no folded part from the previous tab leaks.
    #[test]
    fn cp34_live_owner_replaces_draft_across_tab_switches() {
        let mut live = LiveDraft::new();
        let mut text = String::new();
        let mut cursor = 0;
        let mut parts = Vec::new();

        live.replace(&mut text, &mut cursor, &mut parts, "tab A draft".to_owned(), 3, Vec::new());
        assert_eq!(text, "tab A draft");
        assert_eq!(cursor, 3);

        live.replace(&mut text, &mut cursor, &mut parts, "tab B draft".to_owned(), 5, Vec::new());
        assert_eq!(text, "tab B draft");
        assert_eq!(cursor, 5);
        assert!(parts.is_empty());
    }
}
