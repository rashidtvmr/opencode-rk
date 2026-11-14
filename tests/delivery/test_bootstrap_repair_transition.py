"""Bootstrap repair transition/guard/topology proposals in disposable fixtures."""
import hashlib
import json
import os
import pathlib
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))


def git(root, *args, check=True):
    p = subprocess.run(["git", *args], cwd=str(root), text=True,
                       stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if check and p.returncode:
        raise subprocess.CalledProcessError(p.returncode, p.args, p.stdout)
    return p.stdout.strip()


class HookNoopTests(unittest.TestCase):
    def test_auto_merge_noop_row_is_ignored_by_proposed_hook_logic(self):
        # Narrowly verify the proposed hook treats exact 000...0 000...0 AUTO_MERGE as no-op.
        hook = ROOT / "tools" / "recovery_ref_hook.py"
        text = hook.read_text()
        self.assertIn('if old == ZERO and new == ZERO and ref == "AUTO_MERGE":', text)
        idx = text.find('if old == ZERO and new == ZERO and ref == "AUTO_MERGE":')
        self.assertNotEqual(idx, -1)
        self.assertIn('continue', text[idx:idx+120])


class GuardIntegrityTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="guard-repair-")
        self.root = pathlib.Path(self.tmp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        git(self.repo, "init", "-q", "-b", "main-v2")
        git(self.repo, "config", "user.name", "F")
        git(self.repo, "config", "user.email", "f@l")
        (self.repo / "README.md").write_text("x\n")
        (self.repo / "config").mkdir()
        (self.repo / "tools").mkdir()
        (self.repo / "recovery").mkdir()
        # self-contained guard/config for ROOT-centric guard behavior
        shutil.copy(ROOT / "tools/recovery_guard.py", self.repo / "tools/recovery_guard.py")
        shutil.copy(ROOT / "tools/recovery_ref_hook.py", self.repo / "tools/recovery_ref_hook.py")
        cfg = json.loads((ROOT / "config/recovery-mode.json").read_text())
        # minimal approved worktrees: canonical is this fixture repo
        cfg["approvedRecoveryWorktrees"] = {"main-v2": str(self.repo)}
        cfg["requireCanonicalRecoveryConfig"] = False
        (self.repo / "config/recovery-mode.json").write_text(json.dumps(cfg, indent=2) + "\n")
        git(self.repo, "add", ".")
        git(self.repo, "commit", "-qm", "i")
        self.common = pathlib.Path(git(self.repo, "rev-parse", "--git-common-dir"))
        if not self.common.is_absolute():
            self.common = (self.repo / self.common).resolve()
        self.state = self.common / "recovery-state"
        self.state.mkdir(parents=True, exist_ok=True)

    def tearDown(self):
        self.tmp.cleanup()

    def _write_minimal_runtime(self, hook_exists=True, executable=True, effective=True, hash_ok=True,
                               salvage_active_incomplete=False):
        (self.state / "meta.json").write_text(json.dumps({"stateRevision": 1}))
        (self.state / "failures.json").write_text(json.dumps({"queueRevision": 1, "failures": []}))
        (self.state / "gates.json").write_text(json.dumps({"stateRevision": 1, "gates": []}))
        # snapshot: 2 refs so refsScanned mismatch is possible
        snapshot_refs = {"r": "a"*40, "r2": "b"*40}
        if salvage_active_incomplete:
            salvage = {"stateRevision": 1, "queries": {"F-1": {"queryHash": "x", "refsScanned": 1, "matchCount": 1,
                       "selectedCount": 1, "status": "ACTIVE", "candidates": [{"sourceRef": "r", "sourceSha": "a"*40, "aliases": ["r"], "disposition": None}]}}}
            (self.state / "failures.json").write_text(json.dumps({"queueRevision": 1, "failures": [{"id": "F-1", "status": "OPEN", "priority": "P1", "title": "t"}]}))
        else:
            salvage = {"stateRevision": 1, "queries": {}}
        (self.state / "salvage-index.json").write_text(json.dumps(salvage))
        hook_path = self.common / "hooks" / "reference-transaction"
        hook_path.parent.mkdir(parents=True, exist_ok=True)
        driver = self.repo / "tools" / "recovery_ref_hook.py"
        hook_bytes = f"#!/bin/sh\nexec /usr/bin/env python3 {driver} \"$@\"\n".encode()
        if hook_exists:
            hook_path.write_bytes(hook_bytes)
            hook_path.chmod(0o755 if executable else 0o644)
        hook_sha = hashlib.sha256(hook_bytes).hexdigest() if hash_ok else "0" * 64
        # provide minimal protected blobs to avoid unrelated hard block masking salvage in some cases
        (self.state / "policy.json").write_text(json.dumps({
            "protectedEvaluatorBlobs": {"recovery/failures.json": git(self.repo, "hash-object", "recovery/failures.json")} if (self.repo/"recovery/failures.json").exists() else {},
            "referenceHookSha256": hook_sha,
        }))
        (self.state / "ref-policy.json").write_text(json.dumps({
            "canonicalHead": "main-v2", "mutableHeads": ["main-v2"],
            "frozenHeads": {}, "protectedPaths": [],
            "canonicalWriteTokenSha256": hashlib.sha256(b"tok").hexdigest(),
        }))
        tok = self.state / "canonical-write.token"
        tok.write_text("tok")
        tok.chmod(0o600)
        git(self.repo, "config", "core.hooksPath", str(hook_path.parent) if effective else "")
        snap = self.repo / "recovery"
        (snap / "legacy-snapshot.json").write_text(json.dumps({"refs": snapshot_refs}))
        (snap / "failures.json").write_text(json.dumps({"failures": []}))
        (snap / "phase1-gates.json").write_text(json.dumps({"gates": []}))

    def _run_guard(self):
        env = os.environ.copy()
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        return subprocess.run([sys.executable, str(self.repo / "tools/recovery_guard.py")],
                              cwd=str(self.repo), text=True, capture_output=True, env=env)

    def _assert_blocked(self, proc, needle):
        self.assertNotEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn(needle, proc.stdout + proc.stderr)

    def test_missing_hook_blocks(self):
        self._write_minimal_runtime(hook_exists=False)
        self._assert_blocked(self._run_guard(), "hook")

    def test_nonexecutable_hook_blocks(self):
        self._write_minimal_runtime(executable=False)
        self._assert_blocked(self._run_guard(), "hook")

    def test_hash_changed_hook_blocks(self):
        self._write_minimal_runtime(hash_ok=False)
        self._assert_blocked(self._run_guard(), "hook")

    def test_ineffective_hook_blocks(self):
        self._write_minimal_runtime(effective=False)
        self._assert_blocked(self._run_guard(), "hook")

    def test_active_incomplete_salvage_blocks(self):
        self._write_minimal_runtime(salvage_active_incomplete=True)
        self._assert_blocked(self._run_guard(), "salvage")


class ConfigTopologyProposalTests(unittest.TestCase):
    def test_feature_topology_proposal_is_exact_and_bounded(self):
        cfg = json.loads((ROOT / "config/recovery-mode.json").read_text())
        refs = [f"refs/heads/recovery/feature-{i:02d}" for i in range(1, 31)]
        self.assertEqual(cfg["featureWorkspacePolicy"]["refs"], refs)
        self.assertEqual(cfg["featureWorkspacePolicy"]["root"],
                         "/Users/mymac/Projects/opencode-rk-recovery-lanes/workspaces")
        fixed = cfg["fixedMutableBranches"]
        for b in [f"recovery/feature-{i:02d}" for i in range(1, 31)]:
            self.assertIn(b, fixed)
        self.assertEqual(fixed[:5], ["main-v2", "recovery/core", "recovery/runtime", "recovery/ui", "recovery/platform"])
        self.assertIn("/Users/mymac/Projects/opencode-rk-recovery-lanes/workspaces",
                      cfg.get("approvedManagedWorkspaceRoots", []))


if __name__ == "__main__":
    unittest.main()
