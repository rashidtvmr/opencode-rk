"""Static RED contract for source-bound final-release platform journeys.

This test deliberately performs no platform work.  It reads the tracked release
template and gate driver only; the platform journeys themselves remain the
frozen, separately owned contracts.  The assertions describe the invocation
boundary that a final exact-SHA release must provide to those journeys.
"""

import json
import pathlib
import unittest


ROOT = pathlib.Path(__file__).resolve().parents[2]
TEMPLATE = ROOT / "release" / "release-gates.manifest.template.json"
DRIVER = ROOT / "release" / "run_release_gates.py"


def _template():
    return json.loads(TEMPLATE.read_text(encoding="utf-8"))


def _gate(manifest, platform, label):
    return next(g for g in manifest["platforms"][platform]["gates"] if g["label"] == label)


class ReleaseRuntimeBindingTest(unittest.TestCase):
    def test_web_final_gate_is_actual_browser_journey_with_exact_sha_bindings(self):
        manifest = _template()
        gate = _gate(manifest, "web", "web-journey-real-router")
        command = gate["command"]

        self.assertIn("tests/e2e/web_browser_gate.py", command)
        self.assertNotIn("tests/e2e/web_tool_journey_fixture.py", command)
        for token in ("--source-sha", "{sha}", "--binary", "{artifact}/install/bin/oc2",
                      "--build-json", "{artifact}/build.json", "--artifact-dir",
                      "{evidence}/journey"):
            self.assertIn(token, command)
        self.assertIn("--producer", command)
        self.assertIn("--driver-sha256", command)
        self.assertIn("--runner-sha256", command)

    def test_macos_loader_gate_binds_attested_installed_payload(self):
        manifest = _template()
        gate = _gate(manifest, "mac", "macos-loader")
        command = gate["command"]
        env = gate.get("env", {})

        self.assertEqual(command[:2], ["cargo", "test"])
        self.assertEqual(env.get("OC2_NATIVE_BINARY"), "{artifact}/install/bin/oc2")
        self.assertEqual(
            env.get("MAC_OPENTUI_FIXTURE"),
            "{artifact}/install/lib/libopentui.dylib",
        )
        self.assertIn("--build-json", command)
        self.assertIn("{artifact}/build.json", command)

    def test_ubuntu_final_gate_runs_installed_golden_with_all_sha_bindings(self):
        manifest = _template()
        commands = [g["command"] for g in manifest["platforms"]["ubuntu"]["gates"]]
        command = [token for row in commands for token in row]

        self.assertIn("tests/e2e/ubuntu_installed_golden.py", command)
        for token in (
            "--archive", "{artifact}/release.tar.gz", "--checksum",
            "{artifact}/release.tar.gz.sha256", "--build-json", "{artifact}/build.json",
            "--artifact-dir", "{evidence}/ubuntu-installed-golden",
            "--expected-source-sha", "{sha}", "--producer", "{artifact}/build.json",
        ):
            self.assertIn(token, command)


if __name__ == "__main__":
    unittest.main()
