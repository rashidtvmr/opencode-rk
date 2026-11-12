"""Behavior tests for registered persistent feature worktrees and idle config reconciliation."""
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from tools.delivery import engine, jobs, model
from tools.delivery.store import Store


def git(root, *args):
    return subprocess.check_output(["git", *args], cwd=str(root), text=True,
                                   stderr=subprocess.STDOUT).strip()


class ManagedWorktreeTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="managed-wt-")
        self.root = pathlib.Path(self.temp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        git(self.repo, "init", "-q", "-b", "main-v2")
        git(self.repo, "config", "user.name", "Fixture")
        git(self.repo, "config", "user.email", "fixture@localhost.invalid")
        (self.repo / "README.md").write_text("initial\n")
        (self.repo / "check.py").write_text("print('CHECKED 0')\n")
        git(self.repo, "add", ".")
        git(self.repo, "commit", "-qm", "initial")
        self.base = git(self.repo, "rev-parse", "HEAD")
        git(self.repo, "branch", "recovery/core", self.base)
        self.persistent = self.root / "persistent-worktrees"
        self.persistent.mkdir()
        checks = [{"id": "suite", "argv": [sys.executable, "check.py"], "required_output": ["CHECKED"]}]
        self.cfg = {
            "branch": "main-v2", "workers": 4, "lease_seconds": 10, "stage_timeout": 30,
            "attempts": 3, "full_checks": checks, "post_merge_checks": checks,
            "runtime": {"kind": "command", "argv": [sys.executable, "true"]},
            "routes": [{"agent": "fixture-a", "max_parallel": 4}],
            "workspaces": {
                "root": str(self.persistent),
                "allowed_refs": ["refs/heads/main-v2", "refs/heads/recovery/core"],
                "author_ref": "refs/heads/recovery/core",
            },
        }
        self.store = engine.setup(self.repo, self.root / "state", self.cfg)

    def tearDown(self):
        self.temp.cleanup()

    def task(self, tid="A"):
        return {"id": tid, "goal": "Implement observable behavior " + tid,
                "source": "managed worktree fixture",
                "paths": ["features/" + tid + ".txt"], "dependencies": [],
                "checks": [{"id": "feature", "argv": [sys.executable, "-c", "print('1 assertion passed')"],
                            "required_output": ["1 assertion passed"]}]}

    def job(self, tid="A", stage="implement"):
        self.store.admit([self.task(tid)], self.store.meta("config"))
        j = self.store.claim(tid, stage, "fixture-a" if stage in {"implement", "review", "diagnose"} else None, {}, 30)
        self.assertIsNotNone(j, "job should be claimable")
        return j

    def test_config_requires_explicit_persistent_workspace_root_and_allowed_refs(self):
        for bad in (
            {"workspaces": {"allowed_refs": ["refs/heads/main-v2"]}},
            {"workspaces": {"root": str(self.persistent)}},
            {"workspaces": {"root": str(self.root / "nope"), "allowed_refs": ["refs/heads/main-v2"]}},
            {"workspaces": {"root": str(self.persistent), "allowed_refs": []}},
            {"workspaces": {"root": str(self.repo / ".git" / "inside"), "allowed_refs": ["refs/heads/main-v2"]}},
        ):
            with self.subTest(bad=bad):
                with self.assertRaises((ValueError, Exception)):
                    model.config(dict(self.cfg, **bad))

    def test_create_workspace_fails_closed_for_disallowed_ref(self):
        job = self.job()
        # force a disallowed author ref through config mutation in payload context is not allowed;
        # create_workspace must reject if configured author/ref is not in allowed_refs.
        cfg = self.store.meta("config")
        cfg["workspaces"]["allowed_refs"] = ["refs/heads/main-v2"]
        self.store.meta("config", cfg)
        with self.assertRaises(Exception) as cm:
            jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True)
        self.assertIn("topology" if "topology" in str(cm.exception).lower() else "ref", str(cm.exception).lower() + " " + getattr(cm.exception, "kind", ""))

    def test_implementation_workspace_is_registered_persistent_worktree_not_detached_clone(self):
        job = self.job()
        ws = jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True)
        ws = pathlib.Path(ws)
        self.assertTrue(str(ws.resolve()).startswith(str(self.persistent.resolve())),
                        "workspace must live under explicit persistent root")
        # registered git worktree: has .git file pointing to gitdir/worktrees, not a standalone .git directory with init template only
        dotgit = ws / ".git"
        self.assertTrue(dotgit.exists())
        listed = git(self.repo, "worktree", "list", "--porcelain")
        self.assertIn(str(ws.resolve()), listed)
        # must not be inside delivery state workspaces clone area as detached init repo
        self.assertFalse(str(ws).startswith(str(self.store.root / "workspaces")))

    def test_implementation_workspace_retained_across_repair_same_task(self):
        job1 = self.job("A")
        ws1 = pathlib.Path(jobs.create_workspace(self.store, job1, self.repo, self.base, lambda: True))
        owner = ws1 / ".delivery-owner.json"
        self.assertTrue(owner.exists())
        # simulate completion/fence of first attempt so another can be claimed for same task repair
        self.store.finish(job1["id"], job1["token"], {"kind": "failure", "error": "retry"})
        engine.consume(self.store)
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE tasks SET state='ready',stage='implement',eligible_at=0 WHERE id='A'")
        job2 = self.store.claim("A", "implement", "fixture-a", {}, 30)
        self.assertIsNotNone(job2)
        ws2 = pathlib.Path(jobs.create_workspace(self.store, job2, self.repo, self.base, lambda: True))
        self.assertEqual(ws1.resolve(), ws2.resolve())
        listed = git(self.repo, "worktree", "list", "--porcelain")
        self.assertIn(str(ws1.resolve()), listed)
        self.assertTrue((ws2 / ".git").exists(), "registered worktree must be retained across repair")

    def test_review_workspace_is_read_only_and_does_not_share_mutable_author_files(self):
        # prepare an implementation author workspace with uncommitted mutable content
        impl = self.job("A", "implement")
        author_ws = pathlib.Path(jobs.create_workspace(self.store, impl, self.repo, self.base, lambda: True))
        mutable = author_ws / "author-local.txt"
        mutable.write_text("mutable\n")
        self.store.finish(impl["id"], impl["token"], {"kind": "candidate", "base": self.base,
                                                     "candidate": self.base, "workspace": str(author_ws),
                                                     "author": impl["id"], "changed_paths": []})
        engine.consume(self.store)
        # force task into review state pointing at author workspace/candidate
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE tasks SET state='ready',stage='review',candidate=?,workspace=?,author=?,eligible_at=0 WHERE id='A'",
                       (self.base, str(author_ws), impl["id"]))
        review = self.store.claim("A", "review", "fixture-a", {}, 30)
        self.assertIsNotNone(review)
        payload = {"stage": "review", "task": self.task("A"), "candidate": self.base,
                   "workspace": str(author_ws), "base": self.base, "author": impl["id"]}
        # create_workspace for review must not be the same mutable path
        review_ws = pathlib.Path(jobs.create_workspace(self.store, review, self.repo, self.base, lambda: True))
        self.assertNotEqual(review_ws.resolve(), author_ws.resolve(),
                            "review workspace must not share mutable author files")
        self.assertFalse((review_ws / "author-local.txt").exists(),
                         "review workspace must be isolated from uncommitted author state")

    def test_idle_config_reconciliation_preserves_historical_candidate_state(self):
        self.store.admit([self.task("A")], self.store.meta("config"))
        ws_path = str(self.persistent / "old")
        with self.store.connection(write=True) as cx:
            cx.execute("""UPDATE tasks SET state='ready',stage='review',base=?,candidate=?,workspace=?,
                          reviews=?,report=?,author=?,changed_paths=?,updated=? WHERE id='A'""",
                       (self.base, "c" * 40, ws_path, json.dumps([{"verdict": "APPROVE"}]),
                        "negative verdict history kept", "author1", json.dumps(["features/A.txt"]), 1.0))
        new_cfg = dict(self.cfg)
        new_cfg["routes"] = [{"agent": "fixture-a", "max_parallel": 2}]
        store = engine.setup(self.repo, self.store.root, new_cfg)
        row = store.tasks()[0]
        self.assertEqual(row["base"], self.base)
        self.assertEqual(row["candidate"], "c" * 40)
        self.assertEqual(row["workspace"], ws_path)
        self.assertEqual(row["author"], "author1")
        self.assertEqual(row["changed_paths"], json.dumps(["features/A.txt"]))
        self.assertEqual(row["report"], "negative verdict history kept")
        self.assertEqual(row["reviews"], "[]", "old approvals/checks must be invalidated")
        self.assertEqual(row["state"], "ready")
        self.assertEqual(row["stage"], "review")


class ProductionConfigTests(unittest.TestCase):
    def test_delivery_workflow_routes_match_requested_bounded_agents(self):
        cfg_path = ROOT / "config" / "delivery-workflow.json"
        cfg = json.loads(cfg_path.read_text())
        routes = cfg.get("routes", [])
        by_agent = {r["agent"]: r for r in routes}
        expected = {
            "opencode-go-crouton-alpha-free",
            "opencode-go-iceman-contributor-free",
            "xkiro-gpt-6-luna",
            "tokenharbor-glm-5.3-flash",
        }
        self.assertEqual(set(by_agent.keys()), expected)
        for r in routes:
            self.assertIsInstance(r.get("max_parallel"), int)
            self.assertGreaterEqual(r["max_parallel"], 1)
            self.assertLessEqual(r["max_parallel"], 48)


if __name__ == "__main__":
    unittest.main()
