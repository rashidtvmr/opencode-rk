"""Real Store/API regressions for exact retained-package workspace adoption."""
import hashlib
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest
import uuid

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from tools.delivery import engine, jobs


def git(repo, *args):
    return subprocess.check_output(["git", *args], cwd=repo, text=True).strip()


class RetainedPackageAdmissionTests(unittest.TestCase):
    def setUp(self):
        evidence = pathlib.Path(os.environ.get("R8_TEST_ROOT", "/Users/mymac/Projects/.oc2-features-20261103/artifacts/parity-20261112/activation-authorized-20261113/retained-package-repair/complete-executed"))
        self.root = evidence / uuid.uuid4().hex
        self.root.mkdir(parents=True)
        self.repo = self.root / "repo"; self.repo.mkdir()
        git(self.repo, "init", "-q", "-b", "main-v2")
        git(self.repo, "config", "user.name", "Fixture")
        git(self.repo, "config", "user.email", "fixture@invalid")
        for rel, data in {"README.md": "base\n", "tools/delivery/jobs.py": "retained bytes\n", "check.py": "print('CHECKED')\n"}.items():
            p = self.repo / rel; p.parent.mkdir(parents=True, exist_ok=True); p.write_text(data)
        git(self.repo, "add", "."); git(self.repo, "commit", "-qm", "retained base")
        self.old = git(self.repo, "rev-parse", "HEAD")
        git(self.repo, "branch", "recovery/core", self.old)
        self.worktrees = self.root / "worktrees"; self.worktrees.mkdir()
        self.evidence = self.root / "evidence"; self.evidence.mkdir()
        self.builds = self.root / "builds"; self.builds.mkdir()
        self.workspace = self.worktrees / "retained-core"
        git(self.repo, "worktree", "add", str(self.workspace), "recovery/core")
        # Dirty owned package content deliberately includes an EXISTING tracked
        # file left unstaged.  This is the real retained-package failure mode:
        # the index still has the source baseline while the working tree has
        # the controller-approved bytes.  Never clean or stage it here.
        (self.workspace / "tools/delivery/jobs.py").write_text("retained working implementation\n")
        extra = self.workspace / "tools/delivery/retained_extra.py"
        extra.write_text("owned retained addition\n")
        self.paths = ["tools/delivery/jobs.py", "tools/delivery/retained_extra.py"]
        self.files = {rel: hashlib.sha256((self.workspace / rel).read_bytes()).hexdigest() for rel in self.paths}
        self.common = pathlib.Path(git(self.repo, "rev-parse", "--git-common-dir"))
        if not self.common.is_absolute(): self.common = (self.repo / self.common).resolve()
        self.adapter = self.root / "fixture-agent.py"
        self.adapter.write_text("import json,sys\nprint(json.dumps({'verdict':'APPROVE','findings':['fixture reviewed exact candidate']}) if sys.argv[1]=='review' else 'fixture implementation')\n")
        checks = [{"id":"suite", "argv":[sys.executable,"check.py"], "required_output":["CHECKED"]}]
        self.cfg = {"branch":"main-v2", "workers":2, "lease_seconds":60, "stage_timeout":30,
            "attempts":3, "min_free_bytes":1024, "full_checks":checks, "post_merge_checks":checks,
            "runtime":{"kind":"command", "argv":[sys.executable,str(self.adapter),"{stage}"]},
            "routes":[{"agent":"fixture-a","max_parallel":2},{"agent":"fixture-b","max_parallel":2}],
            "workspaces":{"root":str(self.worktrees),"allowed_refs":["refs/heads/main-v2","refs/heads/recovery/core"],
                "author_ref":"refs/heads/recovery/core","feature_refs":["refs/heads/recovery/core"],
                "evidence_root":str(self.evidence),"build_root":str(self.builds)},
            "retained_package_authorization":{"task_id":"retained-core","paths":self.paths,
                "workspace":str(self.workspace.resolve()),"common_git_dir":str(self.common),"base":self.old,
                "source_head":self.old,"feature_ref":"refs/heads/recovery/core","files":self.files}}
        self.state = self.root / "state"
        self.store = engine.setup(self.repo, self.state, self.cfg)
        self.task = {"id":"retained-core","goal":"Adopt and checkpoint exact retained core package",
            "source":"Explicit retained package scoped authority", "paths":["tools/delivery/jobs.py", *self.paths],"dependencies":[],
            "retained_package":{"workspace":str(self.workspace.resolve()),"base":self.old,"source_head":self.old,
                "common_git_dir":str(self.common),"feature_ref":"refs/heads/recovery/core","files":self.files},
            "checks":[{"id":"retained","argv":[sys.executable,"-c","print('retained check passed')"],"required_output":["retained check passed"]}]}

    def test_real_retained_adoption_review_test_publish_and_fresh_postcheck(self):
        task_spec = dict(self.task, reviews=2, priority=1)
        self.task = task_spec
        self.store.admit([self.task], self.store.meta("config"))
        job = self.store.claim("retained-core", "implement", "fixture-a", {}, 60)
        self.assertIsNotNone(job)
        ws = pathlib.Path(jobs.create_workspace(self.store, job, self.repo, self.old,
                                                  lambda: self.store.valid(job["id"], job["token"])))
        self.assertEqual(ws, self.workspace.resolve())
        self.assertEqual(git(ws, "rev-parse", "HEAD"), self.old)
        self.assertTrue((ws / "tools/delivery/retained_extra.py").is_file())
        candidate, changed = jobs._checkpoint_reserved(self.store, job, ws, self.old,
            self.task, self.store.meta("config"), "refs/heads/recovery/core")
        self.assertEqual(git(self.repo, "rev-parse", "refs/heads/recovery/core"), candidate)
        self.assertEqual(git(self.repo, "rev-parse", candidate + "^"), self.old)
        self.assertEqual(set(changed), {"tools/delivery/jobs.py", "tools/delivery/retained_extra.py"})
        self.assertEqual((self.workspace / "tools/delivery/jobs.py").read_text(), "retained working implementation\n")
        self.assertEqual((ws / "tools/delivery/retained_extra.py").read_text(), "owned retained addition\n")
        self.store.finish(job["id"], job["token"], {"kind":"candidate","base":self.old,"candidate":candidate,
            "workspace":str(ws),"author":job["id"],"changed_paths":changed})
        engine.consume(self.store)
        def run_stage(stage, route=None, payload=None):
            task_row = self.store.tasks()[0]
            base_payload = {"candidate": task_row["candidate"], "base": task_row["base"],
                "workspace": task_row["workspace"], "author": task_row["author"],
                "reviews": json.loads(task_row["reviews"] or "[]"), "publish_enabled": True,
                "report": ""}
            if payload: base_payload.update(payload)
            claimed = self.store.claim("retained-core", stage, route, base_payload, 120)
            self.assertIsNotNone(claimed, (stage, task_row["state"], task_row["stage"]))
            result = jobs.stage(self.store, claimed)
            self.store.finish(claimed["id"], claimed["token"], result)
            engine.consume(self.store)
            return result

        run_stage("review", "fixture-a")
        run_stage("review", "fixture-a")
        run_stage("test")
        # Move canonical independently after old-candidate tests but before prepare.
        (self.repo / "README.md").write_text("independent canonical advancement\n")
        git(self.repo, "add", "README.md"); git(self.repo, "commit", "-m", "independent canonical advancement")
        current = git(self.repo, "rev-parse", "main-v2")
        prepared = run_stage("prepare")
        self.assertEqual(prepared["kind"], "prepared")
        final_candidate = self.store.tasks()[0]["candidate"]
        self.assertEqual(self.store.tasks()[0]["base"], current)
        self.assertEqual(git(self.repo, "rev-parse", final_candidate + "^"), current)
        self.assertEqual(git(self.workspace, "rev-parse", "HEAD"), candidate)
        run_stage("review", "fixture-a")  # fresh review bound to prepared SHA
        run_stage("review", "fixture-b")  # separate reviewer job/identity
        run_stage("test")                # fresh tests bound to prepared SHA
        run_stage("prepare")              # controller prepare after fresh checks
        row = self.store.tasks()[0]
        self.assertIn(row["stage"], {"prepare", "publish"}, row)
        pub_payload = {"task": json.loads(row["spec"]), "candidate": row["candidate"], "base": row["base"],
            "workspace": row["workspace"], "author": row["author"], "reviews": json.loads(row["reviews"]),
            "publish_enabled": True, "spec_hash": row["spec_hash"]}
        pubjob = self.store.claim("retained-core", "publish", None, pub_payload, 120)
        self.assertIsNotNone(pubjob)
        outcome = jobs.publish(self.store, pubjob, json.loads(pubjob["payload"]), self.store.meta("config"),
                               lambda: self.store.valid(pubjob["id"], pubjob["token"]), self.root / "publish-logs")
        self.assertEqual(outcome["kind"], "accepted", outcome)
        self.assertEqual(git(self.repo, "rev-parse", "main-v2"), final_candidate)
        self.assertIn("independent canonical advancement", git(self.repo, "show", "main-v2:README.md"))
        journal = self.store.publication(pubjob["id"])
        self.assertEqual(journal["state"], "verified")

    def test_retained_branch_alias_is_refused_and_bytes_preserved(self):
        git(self.repo, "worktree", "remove", "--force", str(self.workspace))
        git(self.repo, "branch", "-D", "recovery/core")
        # actual checked-out full ref lives in a different namespace
        git(self.repo, "branch", "core", self.old)
        self.workspace.mkdir(parents=True)
        git(self.repo, "worktree", "add", str(self.workspace), "core")
        extra = self.workspace / "tools/delivery/retained_extra.py"; extra.write_text("preserve alias bytes\n")
        self.files = {rel: hashlib.sha256((self.workspace / rel).read_bytes()).hexdigest() for rel in self.paths}
        self.cfg["retained_package_authorization"]["files"] = self.files
        self.cfg["retained_package_authorization"]["feature_ref"] = "refs/heads/recovery/core"
        self.store = engine.setup(self.repo, self.state, self.cfg)
        self.task["retained_package"]["files"] = self.files
        self.task["retained_package"]["feature_ref"] = "refs/heads/recovery/core"
        self.store.admit([self.task], self.store.meta("config"))
        job = self.store.claim("retained-core", "implement", "fixture-a", {}, 60)
        self.assertFalse(jobs._retained_manifest_matches(self.workspace, self.task["retained_package"]))
        before = extra.read_bytes(); oldref = git(self.repo, "rev-parse", "refs/heads/core")
        with self.assertRaises(Exception): jobs.create_workspace(self.store, job, self.repo, self.old,
             lambda: self.store.valid(job["id"], job["token"]))
        self.assertEqual(extra.read_bytes(), before)
        self.assertEqual(git(self.repo, "rev-parse", "refs/heads/core"), oldref)

    def _claimed_retained_workspace(self):
        self.store.admit([self.task], self.store.meta("config"))
        job = self.store.claim("retained-core", "implement", "fixture-a", {}, 60)
        self.assertIsNotNone(job)
        ws = pathlib.Path(jobs.create_workspace(self.store, job, self.repo, self.old,
                    lambda: self.store.valid(job["id"], job["token"])))
        return job, ws

    def test_changed_manifest_bytes_before_checkpoint_refuse_without_ref_or_head_change(self):
        job, ws = self._claimed_retained_workspace()
        target = ws / "tools/delivery/retained_extra.py"
        target.write_text("changed after adoption\n")
        before = target.read_bytes(); head = git(self.repo, "rev-parse", "HEAD")
        ref = git(self.repo, "rev-parse", "refs/heads/recovery/core")
        with self.assertRaises(Exception):
            jobs._checkpoint_reserved(self.store, job, ws, self.old, self.task,
                                      self.store.meta("config"), "refs/heads/recovery/core")
        self.assertEqual(target.read_bytes(), before)
        self.assertEqual(git(self.repo, "rev-parse", "HEAD"), head)
        self.assertEqual(git(self.repo, "rev-parse", "refs/heads/recovery/core"), ref)

    def test_extra_ignored_and_wrong_owner_adoption_refuse_preserving_bytes(self):
        for kind in ("extra", "ignored", "owner"):
            with self.subTest(kind=kind):
                self.setUp()
                if kind == "extra":
                    extra = self.workspace / "unexpected.py"; extra.write_text("keep\n")
                elif kind == "ignored":
                    (self.workspace / ".gitignore").write_text("ignored.bin\n")
                    ignored = self.workspace / "ignored.bin"; ignored.write_text("keep ignored\n")
                    extra = ignored
                else:
                    extra = self.workspace / ".delivery-owner.json"
                    extra.write_text(json.dumps({"task":"foreign-owner","feature_ref":"refs/heads/recovery/core"}))
                before = extra.read_bytes(); old_ref = git(self.repo, "rev-parse", "refs/heads/recovery/core")
                self.store.admit([self.task], self.store.meta("config"))
                job = self.store.claim("retained-core", "implement", "fixture-a", {}, 60)
                with self.assertRaises(Exception):
                    jobs.create_workspace(self.store, job, self.repo, self.old,
                        lambda: self.store.valid(job["id"], job["token"]))
                self.assertEqual(extra.read_bytes(), before)
                self.assertEqual(git(self.repo, "rev-parse", "refs/heads/recovery/core"), old_ref)

    def test_expired_lease_after_adoption_refuses_checkpoint_preserving_history(self):
        job, ws = self._claimed_retained_workspace()
        ref_before = git(self.repo, "rev-parse", "refs/heads/recovery/core")
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE jobs SET lease_until=0 WHERE id=?", (job["id"],))
            cx.execute("UPDATE workspace_reservations SET lease_until=0 WHERE job=?", (job["id"],))
        target = ws / "tools/delivery/retained_extra.py"; before = target.read_bytes()
        with self.assertRaises(Exception):
            jobs._checkpoint_reserved(self.store, job, ws, self.old, self.task,
                                      self.store.meta("config"), "refs/heads/recovery/core")
        self.assertEqual(target.read_bytes(), before)
        self.assertEqual(git(self.repo, "rev-parse", "refs/heads/recovery/core"), ref_before)

    def test_staged_mismatch_and_symlink_parent_refuse_adoption_preserving_bytes(self):
        for mode in ("staged-mismatch", "symlink-parent"):
            with self.subTest(mode=mode):
                self.setUp()
                if mode == "staged-mismatch":
                    target = self.workspace / "tools/delivery/jobs.py"
                    target.write_text("different staged payload\n"); git(self.workspace, "add", "tools/delivery/jobs.py")
                else:
                    target = self.workspace / "tools/delivery/alias"; target.parent.mkdir(exist_ok=True)
                    actual = self.workspace / "tools/delivery/real-dir"; actual.mkdir()
                    (actual / "retained_extra.py").write_text("owned retained addition\n")
                    target.symlink_to(actual, target_is_directory=True)
                    self.files = {"tools/delivery/jobs.py": self.files["tools/delivery/jobs.py"],
                                  "tools/delivery/alias/retained_extra.py": hashlib.sha256((actual / "retained_extra.py").read_bytes()).hexdigest()}
                    self.paths = list(self.files)
                    self.cfg["retained_package_authorization"]["files"] = self.files
                    self.cfg["retained_package_authorization"]["paths"] = self.paths
                    self.task["retained_package"]["files"] = self.files
                    self.task["retained_package"]["workspace"] = str(self.workspace.resolve())
                    self.task["paths"] = ["tools/delivery/jobs.py", *self.paths]
                before_head = git(self.workspace, "rev-parse", "HEAD")
                before_ref = git(self.repo, "rev-parse", "refs/heads/recovery/core")
                extra_bytes = target.read_bytes() if target.is_file() and not target.is_symlink() else b""
                self.store = engine.setup(self.repo, self.state, self.cfg)
                self.store.admit([self.task], self.store.meta("config"))
                job = self.store.claim("retained-core", "implement", "fixture-a", {}, 60)
                with self.assertRaises(Exception): jobs.create_workspace(self.store, job, self.repo, self.old,
                    lambda: self.store.valid(job["id"], job["token"]))
                self.assertEqual(git(self.workspace, "rev-parse", "HEAD"), before_head)
                self.assertEqual(git(self.repo, "rev-parse", "refs/heads/recovery/core"), before_ref)
                if extra_bytes: self.assertEqual(target.read_bytes(), extra_bytes)


if __name__ == "__main__":
    unittest.main()
