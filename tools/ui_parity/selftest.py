#!/usr/bin/env python3
"""Negative-control self-test for the OC2 UI parity harness.

Proves the comparator catches:
  * a one-cell foreground color change,
  * a cursor move,
  * a width truncation (viewport and row width),
  * a focus move,
  * an extra semantic action trace,
and that recording is deterministic and rejects mixed pins.

Run: python3 tools/ui_parity/selftest.py
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
REPO = TOOLS.parent.parent
sys.path.insert(0, str(TOOLS))
import ui_parity as harness  # noqa: E402
sys.path.insert(0, str(TOOLS / "renderers"))
import oc2_pty  # noqa: E402

PASSED = []


class Options:
    """Compare options used by the direct semantic self-test."""

    max_diffs = 25
    allow_pin_drift = False


def ok(name: str, condition: bool, detail: str = "") -> None:
    if not condition:
        raise AssertionError(f"{name} failed: {detail}")
    PASSED.append(name)
    print(f"PASS {name}")


def write_json(path: Path, value) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=1, sort_keys=True) + "\n", encoding="utf-8")


def run(args):
    return subprocess.run(
        [sys.executable, str(TOOLS / "ui_parity.py")] + args,
        cwd=str(REPO),
        text=True,
        capture_output=True,
        timeout=120,
    )


def diff_kinds(report):
    result = report["results"][0]
    return set(result.get("diff_summary", {}).get("by_kind", {}).keys())


def main() -> int:
    with tempfile.TemporaryDirectory(prefix="oc2-ui-parity-selftest-") as raw:
        root = Path(raw)
        cols, rows = 12, 4
        case = {
            "id": "selftest-static",
            "purpose": "deterministic comparator self-test",
            "viewport": {"columns": cols, "rows": rows},
            "theme": {"name": "opencode", "mode": "dark"},
            "settings": {},
            "state_overrides": {},
            "events": [],
            "clock_ms": 0,
            "expected_rules": ["self-test"],
            "compare": [
                "styled_cells",
                "cursor",
                "layout_and_clipping",
                "focus",
                "semantic_actions",
                "hit_targets",
            ],
            "static_screen": {
                "default_style": {"fg": "#ffffff", "bg": "#000000"},
                "rows": [
                    {
                        "text": "HelloWorld",
                        "w": cols,
                        "spans": [
                            {"c": 0, "n": 5, "fg": "#ff0000", "bg": "#000000"}
                        ],
                    },
                    {"text": "abcdefghijkl", "w": cols, "spans": []},
                    {"text": "second row", "w": cols, "spans": []},
                    {"text": "tail", "w": cols, "spans": []},
                ],
                "cursor": {"row": 1, "col": 2, "visible": True},
                "focus": {"value": "composer", "source": "selftest"},
                "hit_targets": [
                    {"x": 4, "y": 2, "action": "tab.select"},
                ],
                "actions": [
                    {"seq": 0, "type": "key", "key": "x", "applied": True}
                ],
                "theme": {"name": "opencode", "mode": "dark"},
            },
        }
        manifest = {
            "schema": "oc2.ui-parity.manifest/v1",
            "oc2_bin": "{REPO}/target/release/oc2",
            "pins": {
                "product": "opencode-rk",
                "upstream_commit": "450e7b92412c780a7b5a75226bb8d49aaca24e22",
                "opentui_commit": "8d6065a3e60039d16c6ee697692dcfbc46d3c786",
            },
            "renderers": {
                "static": {
                    "command": [
                        "{PYTHON}",
                        "{TOOLS}/renderers/static_json.py",
                    ],
                    "timeout_s": 30,
                    "supports_events": True,
                    "supports_state": True,
                }
            },
            "fixtures": ["cases/selftest-static.json"],
        }
        write_json(root / "cases" / "selftest-static.json", case)
        write_json(root / "manifest.json", manifest)
        common = [
            "--fixture-manifest",
            str(root / "manifest.json"),
            "--golden-dir",
            str(root / "goldens"),
            "--renderer-profile",
            "static",
            "--filter",
            "selftest-static",
        ]
        record = run(["--record", "--force"] + common)
        ok("record exits 0", record.returncode == 0, record.stdout + record.stderr)
        golden_path = root / "goldens" / "selftest-static.golden.json"
        ok("golden written", golden_path.exists())
        first_bytes = golden_path.read_bytes()
        record_again = run(["--record", "--force"] + common)
        ok(
            "record is deterministic",
            record_again.returncode == 0
            and golden_path.read_bytes() == first_bytes,
            "golden bytes differ between identical recordings",
        )
        golden = json.loads(first_bytes)
        ok(
            "golden stores compact cell/style data",
            golden["rows"][0]["text"].startswith("HelloWorld")
            and golden["rows"][0]["spans"][0]["c"] == 0
            and '"\"_style\""' not in json.dumps(golden),
        )

        base_check = run(["--check", "--json-report", str(root / "base.json")] + common)
        ok("baseline check passes", base_check.returncode == 0, base_check.stdout)
        ok(
            "baseline report says pass",
            json.loads((root / "base.json").read_text())["results"][0]["status"] == "pass",
        )

        def mutated(mutation):
            report_path = root / f"{mutation}.json"
            command = json.dumps(
                [
                    sys.executable,
                    str(TOOLS / "renderers" / "static_json.py"),
                    "--mutation",
                    mutation,
                ]
            )
            result = run(
                [
                    "--check",
                    "--json-report",
                    str(report_path),
                    "--renderer-command",
                    command,
                ]
                + common
            )
            return result, json.loads(report_path.read_text())

        result, report = mutated("one_cell_color")
        kinds = diff_kinds(report)
        ok("one-cell color change fails", result.returncode == 1, result.stdout)
        ok("one-cell color reports exactly one fg diff", kinds == {"fg"}, kinds)

        result, report = mutated("cursor_move")
        ok("cursor move fails", result.returncode == 1, result.stdout)
        ok("cursor move reports cursor diff", "cursor" in diff_kinds(report), diff_kinds(report))

        result, report = mutated("width_truncate")
        kinds = diff_kinds(report)
        ok("width truncation fails", result.returncode == 1, result.stdout)
        ok(
            "width truncation reports viewport and row_width",
            {"viewport", "row_width"}.issubset(kinds),
            kinds,
        )

        result, report = mutated("focus_change")
        ok("focus move fails", result.returncode == 1, result.stdout)
        ok("focus move reports focus diff", "focus" in diff_kinds(report), diff_kinds(report))

        result, report = mutated("action_extra")
        ok("extra action fails", result.returncode == 1, result.stdout)
        ok(
            "extra action reports action_trace",
            "action_trace" in diff_kinds(report),
            diff_kinds(report),
        )

        # Semantic observations are an opt-in channel distinct from the
        # physical replay trace. Exercise the comparator directly with the
        # same portable screen envelope used by renderers; this avoids making
        # the deterministic static renderer pretend to be a live observer.
        semantic_expected = dict(golden)
        semantic_expected["semantic_actions"] = [
            {
                "seq": 1,
                "action": "dialog.prompt.edit",
                "focus_target": "dialog.prompt.editor",
                "text_bytes": 1,
                "text_redacted": True,
            }
        ]
        semantic_actual = {
            "schema": harness.SCHEMA_SCREEN,
            "viewport": semantic_expected["viewport"],
            "default_style": semantic_expected["default_style"],
            "theme": semantic_expected["theme"],
            "cursor": semantic_expected["cursor"],
            "focus": semantic_expected["focus"],
            "hit_targets": semantic_expected.get("hit_targets") or [],
            "rows": semantic_expected["rows"],
            "actions": semantic_expected["actions"],
            "semantic_actions": semantic_expected["semantic_actions"] + [
                {
                    "seq": 2,
                    "action": "form.edit",
                    "focus_target": "dialog.form.editor",
                    "text_bytes": 1,
                    "text_redacted": True,
                }
            ],
            "environment": {
                "adapter": semantic_expected["capture"]["adapter"],
                "product": semantic_expected["capture"]["product"],
            },
        }
        semantic_diffs, _ = harness.compare_screens(
            semantic_expected,
            semantic_actual,
            case,
            semantic_expected["capture"]["pins"],
            Options(),
        )
        ok(
            "semantic-only action reports semantic trace",
            "semantic_action_trace" in semantic_diffs.counts,
            semantic_diffs.counts,
        )

        # The PTY adapter is an explicit privacy boundary, not just a JSON
        # copier.  Exercise it with hostile journal-shaped data: dialog/form
        # values and unknown debug fields must be discarded while bounded byte,
        # cursor, focus and selection facts survive.  This keeps the registered
        # semantic PTY self-test meaningful without launching a second product
        # process or pretending that a static renderer produced live facts.
        redacted = oc2_pty.redact_semantic_record(
            {
                "seq": 4,
                "action": "dialog.prompt.edit",
                "classification": "dialog.prompt.edit",
                "focus_target": "dialog.prompt.editor",
                "text_bytes": 3,
                "text_redacted": True,
                "raw": "top-secret prompt",
                "input": {
                    "kind": "text",
                    "key": "byte:120",
                    "text_bytes": 3,
                    "text_redacted": True,
                    "raw": "top-secret input",
                },
                "fingerprint": {
                    "actual_focus_target": "dialog.prompt.editor",
                    "dialog_kind": "prompt",
                    "dialog_prompt_bytes": 3,
                    "dialog_prompt_cursor": 3,
                    "dialog_prompt_cursor_chars": 3,
                    "form_selected": 1,
                    "form_editing": True,
                    "form_cursor": 2,
                    "form_input_bytes": 2,
                    "form_editor_bytes": 2,
                    "form_selected_value_count": 2,
                    "form_selected_value_bytes": 7,
                    "dialog_prompt": {
                        "bytes": 3,
                        "cursor": 3,
                        "cursor_chars": 3,
                        "value": "top-secret prompt",
                    },
                    "form": {
                        "selected": 1,
                        "tab": 0,
                        "editing": True,
                        "cursor": 2,
                        "cursor_chars": 2,
                        "input_bytes": 2,
                        "editor_bytes": 2,
                        "error_bytes": 0,
                        "selected_value_count": 0,
                        "selected_value_bytes": 0,
                        "value": "top-secret form",
                    },
                    "unknown": "top-secret fingerprint field",
                },
            }
        )
        redacted_text = json.dumps(redacted, sort_keys=True)
        ok("PTY semantic redaction removes raw text", "top-secret" not in redacted_text, redacted)
        ok(
            "PTY semantic redaction keeps bounded prompt facts",
            redacted["fingerprint"]["dialog_prompt"] == {"bytes": 3, "cursor": 3, "cursor_chars": 3},
            redacted,
        )
        ok(
            "PTY semantic redaction keeps form edit facts",
            redacted["fingerprint"]["form"]["selected"] == 1
            and redacted["fingerprint"]["form"]["editing"] is True
            and redacted["fingerprint"]["form"]["editor_bytes"] == 2,
            redacted,
        )
        ok(
            "PTY semantic redaction keeps form selection byte facts",
            redacted["fingerprint"]["form"]["selected_value_count"] == 0
            and redacted["fingerprint"]["form"]["selected_value_bytes"] == 0,
            redacted,
        )
        ok(
            "PTY semantic redaction keeps flat bounded facts",
            redacted["fingerprint"]["dialog_prompt_bytes"] == 3
            and redacted["fingerprint"]["dialog_prompt_cursor"] == 3
            and redacted["fingerprint"]["form_selected"] == 1
            and redacted["fingerprint"]["form_editing"] is True
            and redacted["fingerprint"]["form_editor_bytes"] == 2
            and redacted["fingerprint"]["form_selected_value_count"] == 2
            and redacted["fingerprint"]["form_selected_value_bytes"] == 7,
            redacted,
        )
        malformed = oc2_pty.redact_semantic_record(
            {
                "seq": "not-a-number",
                "action": {"raw": "secret"},
                "focus_target": "../../secret",
                "input": {"key": "secret", "text_bytes": -1},
                "fingerprint": {
                    "dialog_prompt": {"bytes": 10**9, "cursor": "secret"},
                    "dialog_kind": {"raw": "secret"},
                },
            }
        )
        ok(
            "PTY semantic redaction rejects malformed facts",
            "secret" not in json.dumps(malformed)
            and "dialog_kind" not in malformed.get("fingerprint", {}),
            malformed,
        )

        # JSON arrays/objects are untrusted journal values.  Redaction must
        # fail closed and return a bounded object rather than raising Python's
        # ``unhashable type`` error while checking an allow-list.
        hostile_types = oc2_pty.redact_semantic_record(
            {
                "action": ["secret"],
                "classification": {"secret": True},
                "fingerprint": {"dialog_kind": ["secret"]},
            }
        )
        ok(
            "PTY semantic redaction handles hostile JSON types",
            "secret" not in json.dumps(hostile_types)
            and "action" not in hostile_types
            and "classification" not in hostile_types,
            hostile_types,
        )

        # Exercise the registered journal reader as well as the pure redactor.
        # The capture must ignore unrelated/malformed journal rows and project a
        # real ui.semantic event without copying raw prompt/form values.
        journal_root = root / "semantic-journal"
        journal_logs = journal_root / "data" / "logs"
        journal_logs.mkdir(parents=True)
        journal_row = {
            "event": "ui.semantic",
            "fields": {
                "seq": 7,
                "action": "form.edit",
                "focus_target": "dialog.form.editor",
                "text_bytes": 3,
                "text_redacted": True,
                "raw": "journal secret",
                "fingerprint": {
                    "dialog_kind": "form",
                    "form": {
                        "selected": 0,
                        "editing": True,
                        "input_bytes": 3,
                        "editor_bytes": 3,
                        "value": "journal secret",
                    },
                },
            },
        }
        (journal_logs / "client-test.jsonl").write_text(
            json.dumps({"event": "input.raw", "fields": {"raw": "journal secret"}})
            + "\n{not-json}\n"
            + json.dumps(journal_row)
            + "\n",
            encoding="utf-8",
        )
        journal_actions = oc2_pty.read_semantic_actions(journal_root, {})
        ok(
            "PTY semantic journal reader projects only redacted observations",
            len(journal_actions) == 1
            and journal_actions[0]["seq"] == 7
            and journal_actions[0]["action"] == "form.edit"
            and journal_actions[0]["fingerprint"]["form"]["editor_bytes"] == 3
            and "journal secret" not in json.dumps(journal_actions),
            journal_actions,
        )

        # The live path is opt-in: the adapter must continue to represent a
        # disabled channel as absent rather than an empty semantic assertion.
        ok(
            "semantic channel remains opt-in",
            oc2_pty.isolated_env({"environment": {}}, root)[0].get("OPENCODE_RK_UI_SEMANTICS") is None,
        )
        opted_env = oc2_pty.isolated_env(
            {"fixture": {"semantic_observations": True}, "environment": {"env": {"OPENCODE_RK_UI_SEMANTICS": "0"}}},
            root,
        )[0]
        ok(
            "semantic channel requires the explicit fixture opt-in",
            opted_env.get("OPENCODE_RK_UI_SEMANTICS") == "1",
            opted_env,
        )

        result, report = mutated("hit_target_extra")
        ok("extra hit target fails", result.returncode == 1, result.stdout)
        ok(
            "extra hit target reports hit_targets",
            "hit_targets" in diff_kinds(report),
            diff_kinds(report),
        )

        # Pin drift must fail unless explicitly allowed.
        expected = harness.load_json(golden_path)
        screen = {
            "schema": harness.SCHEMA_SCREEN,
            "viewport": expected["viewport"],
            "default_style": expected["default_style"],
            "theme": expected["theme"],
            "cursor": expected["cursor"],
            "focus": expected["focus"],
            "hit_targets": expected.get("hit_targets") or [],
            "rows": expected["rows"],
            "actions": expected["actions"],
            "environment": {
                "adapter": expected["capture"]["adapter"],
                "product": expected["capture"]["product"],
            },
        }

        diffs, _ = harness.compare_screens(
            expected, screen, case, {"product": "different"}, Options()
        )
        ok("mixed pins are rejected", "pin_mismatch" in diffs.counts, diffs.counts)

        wide, truncated = harness.expand_row(
            {"text": "界a", "w": 3, "spans": []},
            3,
            {"fg": "#ffffff", "bg": "#000000"},
        )
        ok("wide cell keeps a continuation column", wide[1]["cont"] and not truncated)

        # PAR-16: baseline / optional / experimental / extension separation.
        ok(
            "class: geometry-only settings stay baseline",
            harness.fixture_class({"id": "a", "settings": {"rows": 10}}) == "baseline",
        )
        ok(
            "class: non-geometry settings become optional",
            harness.fixture_class({"id": "a", "settings": {"sidebar": "hide"}})
            == "optional",
        )
        ok(
            "class: new_designs becomes experimental",
            harness.fixture_class({"id": "a", "theme": {"new_designs": True}})
            == "experimental",
        )
        ok(
            "class: extension marker wins",
            harness.fixture_class({"id": "a", "extension": True}) == "extension",
        )
        ok(
            "class: explicit value wins",
            harness.fixture_class({"id": "a", "class": "extension"}) == "extension",
        )
        try:
            harness.validate_fixture_class({"id": "a", "class": "bogus"})
            ok("class: unknown value rejected", False, "no error raised")
        except ValueError:
            ok("class: unknown value rejected", True)

        # A golden recorded as baseline must not satisfy a fixture reclassified
        # to another class.
        expected_baseline = harness.load_json(golden_path)
        expected_baseline = dict(expected_baseline)
        expected_baseline["class"] = "baseline"
        reclassified = dict(case)
        reclassified["class"] = "experimental"
        class_diffs, _ = harness.compare_screens(
            expected_baseline, screen, reclassified, expected_baseline["capture"]["pins"], Options()
        )
        ok(
            "class: baseline golden rejected for experimental fixture",
            "fixture_class" in class_diffs.counts,
            class_diffs.counts,
        )

        # --class filter selects only matching fixtures.
        filtered = run(
            ["--list", "--class", "experimental"] + common
        )
        ok(
            "class filter selects nothing for a baseline fixture",
            "selftest-static" not in filtered.stdout,
            filtered.stdout,
        )
        unfiltered = run(["--list"] + common)
        ok(
            "no class filter lists the baseline fixture",
            "selftest-static" in unfiltered.stdout,
            unfiltered.stdout,
        )

        # PAR-22: SHA-bound evidence bundle.
        capture = root / "installed-capture.txt"
        capture.write_text("installed capture fixture\n", encoding="utf-8")
        bundle_path = root / "evidence.json"
        bundle_run = run(
            [
                "--check",
                "--evidence-bundle",
                str(bundle_path),
                "--evidence-command",
                "python3 tools/ui_parity/selftest.py",
                "--installed-capture",
                str(capture),
            ]
            + common
        )
        ok("evidence bundle run exits 0", bundle_run.returncode == 0, bundle_run.stdout + bundle_run.stderr)
        bundle = json.loads(bundle_path.read_text())
        ok("bundle schema", bundle["schema"] == harness.SCHEMA_EVIDENCE, bundle["schema"])
        ok("bundle binds a git sha", len(bundle["rust_sha"]) == 40, bundle["rust_sha"])
        ok(
            "bundle hashes the spec",
            len(bundle["spec"]["checklist_sha256"]) == 64
            and len(bundle["spec"]["fixtures_sha256"]) == 64
            and len(bundle["spec"]["manifest_sha256"]) == 64,
            bundle["spec"],
        )
        ok(
            "bundle hashes the fixture and golden",
            len(bundle["fixture_hashes"]["selftest-static"]) == 64
            and len(bundle["golden_hashes"]["selftest-static"]) == 64,
            (bundle["fixture_hashes"], bundle["golden_hashes"]),
        )
        ok(
            "bundle records the exact test command",
            bundle["test_commands"] == ["python3 tools/ui_parity/selftest.py"],
            bundle["test_commands"],
        )
        ok(
            "bundle hashes the installed capture",
            bundle["installed_captures"][0]["exists"]
            and len(bundle["installed_captures"][0]["sha256"]) == 64,
            bundle["installed_captures"],
        )
        ok(
            "bundle records no failures on a passing run",
            bundle["failures"] == [],
            bundle["failures"],
        )
        ok(
            "bundle counts fixture classes",
            isinstance(bundle["class_counts"], dict)
            and bundle["class_counts"]["baseline"] >= 1,
            bundle["class_counts"],
        )

        kit = harness.load_json(
            REPO / "docs" / "ui-parity" / "opencode-ui-parity-kit" / "checklist.json"
        )
        ok(
            "kit obligations loaded",
            len(kit["items"]) == 223,
            len(kit["items"]),
        )
        fixtures = harness.load_json(
            REPO / "docs" / "ui-parity" / "opencode-ui-parity-kit" / "fixtures.json"
        )
        ok("kit fixture catalog loaded", len(fixtures["cases"]) == 196)

    print(f"\nSELFTEST PASS: {len(PASSED)} checks")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as error:  # noqa: BLE001
        print(f"SELFTEST FAIL: {error}", file=sys.stderr)
        sys.exit(1)
