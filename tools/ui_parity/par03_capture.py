#!/usr/bin/env python3
"""Capture one deterministic fixture through the upstream and Rust adapters.

This is deliberately a small, side-effect-free PAR-03 driver.  It keeps the
two renderer commands independent, but sends the exact same request to both
and compares the portable screen envelope (rather than ANSI bytes).

When a fixture sets ``capture_semantics: true``, the Rust PTY adapter opts the
real production app into its bounded focus/action/hit-region observation
channel and reports those channels from the rendering process.  The result
records the channel provenance so a diff can be attributed to a real semantic
channel rather than a terminal-derived placeholder.
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path


def run(argv: list[str], request: dict, cwd: Path) -> dict:
    process = subprocess.run(
        argv,
        cwd=cwd,
        input=json.dumps(request),
        text=True,
        capture_output=True,
        check=False,
    )
    if process.returncode:
        raise RuntimeError(f"{argv[0]} exited {process.returncode}: {process.stderr.strip()}")
    try:
        result = json.loads(process.stdout)
    except json.JSONDecodeError as error:
        raise RuntimeError(f"{argv[0]} did not emit JSON: {error}") from error
    if result.get("schema") != "oc2.ui-parity.screen/v1":
        raise RuntimeError(f"{argv[0]} emitted unexpected schema")
    return result


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixture", required=True, type=Path)
    parser.add_argument("--rust-bin", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--upstream", type=Path, default=None)
    parser.add_argument(
        "--capture-semantics",
        action="store_true",
        help="opt the production focus/action/hit-region observation channel in for this capture",
    )
    args = parser.parse_args()

    fixture = json.loads(args.fixture.read_text(encoding="utf-8"))
    viewport = fixture["viewport"]
    request = {
        "schema": "oc2.ui-parity.request/v1",
        "fixture": fixture,
        "fixture_class": fixture.get("class", "baseline"),
        "viewport": {"cols": int(viewport["columns"]), "rows": int(viewport["rows"])},
        "theme": fixture.get("theme", {"name": "opencode", "mode": "dark"}),
        "pins": {"upstream_commit": "450e7b92412c780a7b5a75226bb8d49aaca24e22",
                 "opentui_commit": "8d6065a3e60039d16c6ee697692dcfbc46d3c786"},
        # Opt-in only: existing fixtures keep their historical capture envelope.
        # An opted capture drives real production focus/action/hit-region
        # observations from the process that actually rendered the frame.
        "capture_semantics": bool(args.capture_semantics or fixture.get("capture_semantics") is True),
    }
    wrapper = args.repo / "tools/ui_parity/renderers/upstream_opentui.py"
    upstream = args.upstream or Path("/Users/mymac/Projects/.oc2-features-20261103/artifacts/upstream-opentui068")
    # The upstream renderer validates a strict request-key allowlist; the
    # OC2-only opt-in key must not be sent to it. The production observation
    # channel is a local extension, so only the Rust adapter receives it.
    upstream_request = {key: value for key, value in request.items() if key != "capture_semantics"}
    up = run([sys.executable, str(wrapper), "--oracle", str(upstream), "--component"], upstream_request, args.repo)
    rust = run([sys.executable, str(args.repo / "tools/ui_parity/renderers/oc2_pty.py"), "--bin", str(args.rust_bin)], request, args.repo)
    comparable = ("viewport", "default_style", "rows", "cursor", "focus", "hit_targets", "actions")
    diffs = [key for key in comparable if up.get(key) != rust.get(key)]
    # PAR-03 semantic-channel provenance: record it per channel so a channel
    # that was never observed is never attributed to production observation.
    semantics = rust.get("capture_semantics") or {}
    observed = semantics.get("observed") or {}
    if not isinstance(observed, dict):
        observed = {}
    result = {"schema": "oc2.ui-parity.par03/v1", "fixture_id": fixture["id"],
              "upstream": up, "rust": rust, "diff_keys": diffs,
              "semantic_channels": {
                  "enabled": bool(semantics.get("enabled")),
                  "observed": {key: bool(observed.get(key)) for key in ("focus", "actions", "hit_targets")},
                  "source": semantics.get("source", "adapter_placeholder"),
              },
              "identical": not diffs}
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(result, indent=1, sort_keys=True, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps({"fixture_id": fixture["id"], "identical": not diffs, "diff_keys": diffs}))
    return 0 if not diffs else 1


if __name__ == "__main__":
    raise SystemExit(main())
