import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from tools.delivery import jobs


class PublishCapabilityBoundaryTests(unittest.TestCase):
    def fixture(self, enabled, token=True):
        root = pathlib.Path(tempfile.mkdtemp(prefix="publish-boundary-"))
        repo = root / "repo"; repo.mkdir()
        def g(*args):
            return subprocess.check_output(["git", *args], cwd=str(repo), text=True).strip()
        subprocess.check_call(["git", "init", "-q", "-b", "main-v2"], cwd=str(repo))
        g("config", "user.name", "Boundary"); g("config", "user.email", "boundary@invalid")
        (repo / "base").write_text("base\n"); g("add", "base"); g("commit", "-qm", "base")
        base = g("rev-parse", "HEAD"); g("branch", "feature", base); g("checkout", "-q", "feature")
        (repo / "candidate").write_text("candidate\n"); g("add", "candidate"); g("commit", "-qm", "candidate")
        cand = g("rev-parse", "HEAD"); g("checkout", "-q", "main-v2")
        state = repo / ".git" / "recovery-state"; state.mkdir()
        (state / "ref-policy.json").write_text(json.dumps({"canonicalHead":"main-v2","mutableHeads":["main-v2"],"protectedPaths":[],"canonicalWriteTokenSha256":"x"}))
        (repo / ".git" / "hooks").mkdir(exist_ok=True)
        (repo / ".git" / "hooks" / "reference-transaction").write_text("#!/bin/sh\nexit 0\n")
        if token: (state / "canonical-write.token").write_text("synthetic")
        cfg = {"branch":"main-v2", "use_recovery_capability":enabled, "protected_paths":[],"frozen_tests":[],"security_paths":[],"guard_checks":[],"full_checks":[],"post_merge_checks":[]}
        return root, repo, base, cand, cfg

    def test_guarded_disabled_refuses_before_merge(self):
        root, repo, base, cand, cfg = self.fixture(False, True)
        class Store:
            def meta(self, key): return {"repo":str(repo),"config":cfg,"policy_base_sha":base}.get(key)
        with self.assertRaises(Exception):
            jobs.recovery_publication_guard(Store(), cfg)
        self.assertNotEqual(subprocess.check_output(["git","rev-parse","HEAD"],cwd=str(repo),text=True).strip(), cand)

    def test_arbitrary_effective_hook_identity_refuses(self):
        root, repo, base, cand, cfg = self.fixture(True, True)
        hooks = repo / ".git" / "hooks"; driver = hooks / "recovery_ref_hook.driver.py"
        driver.write_text("#!/bin/sh\nexit 0\n"); driver.chmod(0o755)
        hook = hooks / "reference-transaction"; hook.write_text("#!/bin/sh\nexit 0\n"); hook.chmod(0o755)
        policy = json.loads((repo / ".git" / "recovery-state" / "ref-policy.json").read_text())
        import hashlib
        policy["referenceHookSha256"] = hashlib.sha256(hook.read_bytes()).hexdigest()
        policy["referenceHookDriverSha256"] = hashlib.sha256(driver.read_bytes()).hexdigest()
        (repo / ".git" / "recovery-state" / "ref-policy.json").write_text(json.dumps(policy))
        # An arbitrary self-authored identity record is not trusted; the
        # guard consumes the supported producer's sibling policy record.
        (repo / ".git" / "recovery-state" / "policy.json").write_text(json.dumps({
            "referenceHookSha256": "0" * 64,
            "referenceHookDriverSha256": "0" * 64,
        }))
        class Store:
            def meta(self, key): return {"repo":str(repo),"config":cfg,"policy_base_sha":base}.get(key)
        with self.assertRaises(Exception):
            jobs.recovery_publication_guard(Store(), cfg)

    def test_guarded_missing_token_refuses_before_merge(self):
        root, repo, base, cand, cfg = self.fixture(True, False)
        class Store:
            def meta(self, key): return {"repo":str(repo),"config":cfg,"policy_base_sha":base}.get(key)
        with self.assertRaises(Exception):
            jobs.recovery_publication_guard(Store(), cfg)

    def test_unguarded_disabled_does_not_refuse(self):
        root, repo, base, cand, cfg = self.fixture(False, False)
        (repo / ".git" / "hooks" / "reference-transaction").unlink()
        (repo / ".git" / "recovery-state" / "ref-policy.json").unlink()
        class Store:
            def meta(self, key): return {"repo":str(repo),"config":cfg,"policy_base_sha":base}.get(key)
        jobs.recovery_publication_guard(Store(), cfg)

    def test_partial_policy_or_hook_fails_closed(self):
        for policy_only in (True, False):
            root, repo, base, cand, cfg = self.fixture(False, True)
            if policy_only:
                (repo / ".git" / "hooks" / "reference-transaction").unlink()
            else:
                (repo / ".git" / "recovery-state" / "ref-policy.json").unlink()
            class Store:
                def meta(self, key): return {"repo":str(repo),"config":cfg,"policy_base_sha":base}.get(key)
            with self.assertRaises(Exception):
                jobs.recovery_publication_guard(Store(), cfg)


if __name__ == "__main__": unittest.main()
