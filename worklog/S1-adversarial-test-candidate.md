S1 source-only adversarial tests, candidate descendant of 372e7e92.
Base product revision: 9dc74a25a272bd79bd80684bd75a87dbdf9667c5.
Only added test files plus this worklog; no product/frozen tests changed.
Expected meaningful regressions: generation-only external approval escalation;
rejecting A must not dispatch B from same provider batch; authenticated
interrupt must clear pending approval and reject stale reply while admitting
next turn. Compilation/RED status pending serial test-owner gate.
