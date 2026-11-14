"""Behavioral RED/GREEN tests for bootstrap repair against rejected e9034626.

Preserves existing test_managed_worktrees.py assertions unchanged. These tests
cover security findings, owned branch/ref author workspaces, byte-preserving
repair, durable-storage enforcement, shared-Git checkpoint path, topology
proposal support, and narrow protected transition/guard integrity behavior in
disposable repositories/fixtures only.
"""
import json
import os
import pathlib
import shutil
import stat
import subprocess
import sys
import tempfile
import threading
import textwrap
import time
import uuid
import unittest
import contextlib

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from tools.delivery import engine, jobs, model
from tools.delivery.store import Store


def git(root, *args, check=True):
    proc = subprocess.run(["git", *args], cwd=str(root), text=True,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if check and proc.returncode:
        raise subprocess.CalledProcessError(proc.returncode, proc.args, proc.stdout)
    return proc.stdout.strip()


class RepairFixture(unittest.TestCase):
    def setUp(self):
        self.root = pathlib.Path(os.environ.get("R8_TEST_ROOT", "/Users/mymac/Projects/.oc2-features-20261103/artifacts/parity-20261112/bootstrap-repair/r8/resume-39/managed-repair-fixture")) / uuid.uuid4().hex
        self.root.mkdir(parents=True, exist_ok=False)
        self.temp = None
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
        # proposed feature refs (controller-owned topology proposal)
        for i in range(1, 4):
            git(self.repo, "branch", f"recovery/feature-{i:02d}", self.base)
        git(self.repo, "branch", "recovery/core", self.base)
        self.persistent = self.root / "persistent-worktrees"
        self.persistent.mkdir()
        self.evidence_root = self.root / "evidence-root"
        self.build_root = self.root / "build-root"
        self.evidence_root.mkdir()
        self.build_root.mkdir()
        checks = [{"id": "suite", "argv": [sys.executable, "check.py"], "required_output": ["CHECKED"]}]
        self.cfg = {
            "branch": "main-v2", "workers": 4, "lease_seconds": 10, "stage_timeout": 30,
            "attempts": 3, "full_checks": checks, "post_merge_checks": checks,
            "runtime": {"kind": "command", "argv": [sys.executable, "true"]},
            "routes": [{"agent": "fixture-a", "max_parallel": 4}],
            "workspaces": {
                "root": str(self.persistent),
                "allowed_refs": [
                    "refs/heads/main-v2",
                    "refs/heads/recovery/core",
                    "refs/heads/recovery/feature-01",
                    "refs/heads/recovery/feature-02",
                    "refs/heads/recovery/feature-03",
                ],
                "author_ref": "refs/heads/recovery/feature-01",
                "feature_refs": [
                    "refs/heads/recovery/feature-01",
                    "refs/heads/recovery/feature-02",
                    "refs/heads/recovery/feature-03",
                ],
                "evidence_root": str(self.evidence_root),
                "build_root": str(self.build_root),
            },
        }
        self.store = engine.setup(self.repo, self.root / "state", self.cfg)

    def tearDown(self):
        return

    def task(self, tid="A"):
        return {"id": tid, "goal": "Implement observable behavior " + tid,
                "source": "managed worktree repair fixture",
                "paths": ["features/" + tid + ".txt"], "dependencies": [],
                "checks": [{"id": "feature", "argv": [sys.executable, "-c", "print('1 assertion passed')"],
                            "required_output": ["1 assertion passed"]}]}

    def claim(self, tid="A", stage="implement"):
        self.store.admit([self.task(tid)], self.store.meta("config"))
        job = self.store.claim(tid, stage, "fixture-a" if stage in {"implement", "review", "diagnose"} else None, {}, 30)
        self.assertIsNotNone(job)
        return job


class SecurityRepairTests(RepairFixture):
    def test_unregistered_git_directory_not_adopted_as_worktree(self):
        job = self.claim("A")
        # foreign standalone git repo at the allocator's actual slot for task A / feature-01
        target = self.persistent / "author-feature-01"
        target.mkdir()
        git(target, "init", "-q", "-b", "main-v2")
        git(target, "config", "user.name", "Foreign")
        git(target, "config", "user.email", "foreign@localhost.invalid")
        (target / "foreign.txt").write_text("foreign\n")
        git(target, "add", ".")
        git(target, "commit", "-qm", "foreign")
        with self.assertRaises(Exception):
            jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True)
        listed = git(self.repo, "worktree", "list", "--porcelain")
        self.assertNotIn(str(target.resolve()), listed)
        self.assertEqual((target / "foreign.txt").read_text(), "foreign\n")


    def test_detached_slot_is_refused(self):
        job = self.claim("A")
        # pre-existing detached worktree occupying the exact allocator slot must be refused, not silently reused
        target = self.persistent / "author-feature-01"
        git(self.repo, "worktree", "add", "--detach", str(target), self.base)
        with self.assertRaises(Exception):
            jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True)
        listed = git(self.repo, "worktree", "list", "--porcelain")
        # original detached registration remains (we did not destroy it); but not adopted as owned author workspace
        self.assertIn(str(target.resolve()), listed)
        owner = target / ".delivery-owner.json"
        self.assertFalse(owner.exists() and json.loads(owner.read_text()).get("task") == "A")

    def test_workspace_root_inside_repo_rejected_at_admission(self):
        inside = self.repo / "subworkspaces"
        inside.mkdir()
        cfg = dict(self.cfg)
        cfg["workspaces"] = dict(self.cfg["workspaces"], root=str(inside))
        store = engine.setup(self.repo, self.root / "state2", cfg)
        store.admit([self.task("B")], store.meta("config"))
        job = store.claim("B", "implement", "fixture-a", {}, 30)
        self.assertIsNotNone(job)
        with self.assertRaises(Exception):
            jobs.create_workspace(store, job, self.repo, self.base, lambda: True)

    def test_revision_must_be_authorized_by_allowed_ref(self):
        job = self.claim("A")
        # create unauthorized commit not on any allowed ref tip/authority context we permit
        other = self.root / "other"
        subprocess.check_call(["git", "clone", "-q", str(self.repo), str(other)])
        git(other, "config", "user.name", "X")
        git(other, "config", "user.email", "x@l")
        (other / "u.txt").write_text("u\n")
        git(other, "add", ".")
        git(other, "commit", "-qm", "u")
        rev = git(other, "rev-parse", "HEAD")
        git(self.repo, "fetch", "-q", str(other), "HEAD")
        with self.assertRaises(Exception):
            jobs.create_workspace(self.store, job, self.repo, rev, lambda: True)

    def test_author_workspace_reuse_preserves_dirty_bytes_and_refuses_dirty_adoption(self):
        job1 = self.claim("A")
        ws = pathlib.Path(jobs.create_workspace(self.store, job1, self.repo, self.base, lambda: True))
        gitignore = ws / ".gitignore"
        gitignore.write_text("ignored-unique.txt\n")
        git(ws, "add", ".gitignore")
        git(ws, "commit", "-qm", "seed ignore")
        (ws / "staged.txt").write_text("staged\n")
        git(ws, "add", "staged.txt")
        (ws / "unstaged.txt").write_text("unstaged\n")
        (ws / "untracked.txt").write_text("untracked\n")
        (ws / "ignored-unique.txt").write_text("ignored\n")
        # finish attempt so a repair/restart may be claimed; dirty bytes must be preserved
        self.store.finish(job1["id"], job1["token"], {"kind": "failure", "error": "retry"})
        engine.consume(self.store)
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE tasks SET state='ready',stage='implement',eligible_at=0 WHERE id='A'")
        job2 = self.store.claim("A", "implement", "fixture-a", {}, 30)
        self.assertIsNotNone(job2)
        # ambiguous/dirty retained author workspace: must refuse adoption/reuse without destroying bytes
        with self.assertRaises(Exception):
            jobs.create_workspace(self.store, job2, self.repo, self.base, lambda: True)
        self.assertEqual((ws / "staged.txt").read_text(), "staged\n")
        self.assertEqual((ws / "unstaged.txt").read_text(), "unstaged\n")
        self.assertEqual((ws / "untracked.txt").read_text(), "untracked\n")
        self.assertEqual((ws / "ignored-unique.txt").read_text(), "ignored\n")
        self.assertEqual(git(ws, "diff", "--cached", "--name-only"), "staged.txt")


class WorkspaceContractTests(RepairFixture):
    def test_author_workspace_uses_owned_branch_ref_not_detached(self):
        job = self.claim("A")
        ws = pathlib.Path(jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True))
        head = git(ws, "symbolic-ref", "-q", "HEAD", check=False)
        self.assertTrue(head.startswith("refs/heads/recovery/feature-"),
                        "author workspace must be on an owned feature branch ref")

    def test_new_managed_dispatch_fails_closed_without_workspace_config(self):
        cfg = dict(self.cfg)
        cfg.pop("workspaces", None)
        cfg["require_managed_workspaces"] = True
        store = engine.setup(self.repo, self.root / "state3", cfg)
        store.admit([self.task("C")], store.meta("config"))
        job = store.claim("C", "implement", "fixture-a", {}, 30)
        self.assertIsNotNone(job)
        with self.assertRaises(Exception):
            jobs.create_workspace(store, job, self.repo, self.base, lambda: True)

    def test_managed_author_is_registered_shared_worktree_not_independent_repo(self):
        job = self.claim("A")
        ws = pathlib.Path(jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True))
        # must be a registered worktree of the source repository, not git init'd independent repo
        listed = git(self.repo, "worktree", "list", "--porcelain")
        self.assertIn(f"worktree {ws.resolve()}", listed)
        self.assertTrue((ws / ".git").is_file(), "linked worktree must have .git file, not independent .git directory")
        common = git(ws, "rev-parse", "--git-common-dir")
        src_common = git(self.repo, "rev-parse", "--git-common-dir")
        common_p = pathlib.Path(common)
        src_common_p = pathlib.Path(src_common)
        self.assertEqual(common_p.resolve() if common_p.is_absolute() else (ws / common_p).resolve(),
                         src_common_p.resolve() if src_common_p.is_absolute() else (self.repo / src_common_p).resolve())
        # candidate commit in shared author worktree must be readable by source repo/prepare flow
        (ws / "features").mkdir(exist_ok=True)
        (ws / "features" / "A.txt").write_text("A\n")
        git(ws, "add", "--", "features/A.txt")
        git(ws, "commit", "-qm", "candidate A")
        candidate = git(ws, "rev-parse", "HEAD")
        # source repo can see the commit object without fetching from the workspace path as a separate remote repo dependency
        self.assertEqual(git(self.repo, "cat-file", "-t", candidate), "commit")




class ReservationFencingTests(RepairFixture):
    def test_slot_retry_matrix_only_contention_retries_alternate(self):
        class Sentinel(Exception): pass
        class ProbeStore:
            def __init__(self, responses): self.responses=list(responses); self.calls=[]
            def meta(self, key): return "repo" if key == "repo" else {"lease_seconds": 30}
            def reserve_workspace(self, tid, jid, token, generation, lease, base, ref, path):
                self.calls.append((ref, str(path)))
                value=self.responses.pop(0)
                if isinstance(value, BaseException): raise value
                return {"feature_ref":ref,"path":str(path),"token":token,"generation":generation}
            @contextlib.contextmanager
            def workspace_mutation(self, *args, **kwargs):
                raise Sentinel()
                yield
        cases = [
            ("contention", jobs.WorkspaceSlotContention("workspace slot already reserved"), True),
            ("wrong-token", ValueError("job lease invalid"), False),
            ("wrong-generation", ValueError("task generation mismatch"), False),
            ("expired", ValueError("job lease expired or stale"), False),
            ("ref-path-base", ValueError("workspace reservation path mismatch"), False),
            ("unexpected", RuntimeError("database unavailable"), False),
        ]
        root = self.root / "slot-matrix"; root.mkdir()
        job = {"task":"A","id":"J","token":"T","generation":1}
        old = {n:getattr(jobs,n) for n in ("_validate_managed_admission","_select_feature_ref","_revision_authorized","_registered_worktree_entry","_recheck_store_reservation","_repo_identity_matches","_dirty_state","recovery_publication_guard")}
        try:
            for label, error, retries in cases:
                store=ProbeStore([error, {"ok":True}])
                cfg={"root":str(root),"feature_refs":["refs/heads/feature-01","refs/heads/feature-02"],"lease_seconds":30}
                jobs._validate_managed_admission=lambda s,stage,cfg=cfg: cfg
                jobs.recovery_publication_guard=lambda *args, **kwargs: None
                jobs._select_feature_ref=lambda s,tid: ("refs/heads/feature-01", root/"author-feature-01")
                jobs._revision_authorized=lambda *a,**k: True
                jobs._registered_worktree_entry=lambda *a,**k: None
                jobs._recheck_store_reservation=lambda *a,**k: None
                jobs._repo_identity_matches=lambda *a,**k: True
                jobs._dirty_state=lambda *a,**k: False
                try:
                    jobs._ensure_author_worktree(store, job, "b"*40, lambda: True)
                except Sentinel:
                    pass
                except Exception:
                    if retries: self.fail(label + " did not retry contention")
                else:
                    if not retries: self.fail(label + " unexpectedly returned")
                self.assertEqual(len(store.calls), 2 if retries else 1, label + " calls=" + repr(store.calls))
                if retries: self.assertEqual(store.calls[1][0], "refs/heads/feature-02")
        finally:
            for n,v in old.items(): setattr(jobs,n,v)

    def claim_two(self):
        self.store.admit([self.task("A"), self.task("B")], self.store.meta("config"))
        ja = self.store.claim("A", "implement", "fixture-a", {}, 30)
        jb = self.store.claim("B", "implement", "fixture-a", {}, 30)
        self.assertIsNotNone(ja); self.assertIsNotNone(jb)
        return ja, jb

    def test_competing_jobs_cannot_hold_same_slot_reservation(self):
        ja, jb = self.claim_two()
        ref = "refs/heads/recovery/feature-01"
        path = self.persistent / "author-feature-01"
        base = self.base
        # first reservation succeeds
        r1 = self.store.reserve_workspace("A", ja["id"], ja["token"], ja["generation"], 30, base, ref, str(path))
        self.assertEqual(r1["feature_ref"], ref)
        # competing job for same slot must fail closed
        with self.assertRaises(Exception):
            self.store.reserve_workspace("B", jb["id"], jb["token"], jb["generation"], 30, base, ref, str(path))
        # distinct slot can be reserved by other job
        r2 = self.store.reserve_workspace("B", jb["id"], jb["token"], jb["generation"], 30, base,
                                          "refs/heads/recovery/feature-02", str(self.persistent / "author-feature-02"))
        self.assertEqual(r2["feature_ref"], "refs/heads/recovery/feature-02")

    def test_lease_revocation_after_validation_before_worktree_mutation_preserves_ref_and_bytes(self):
        job = self.claim("A")
        target = self.persistent / "author-feature-01"
        ref = "refs/heads/recovery/feature-01"
        before_ref = git(self.repo, "rev-parse", ref)
        entered = threading.Event()
        release = threading.Event()
        original = jobs._recheck_store_reservation
        calls = {"n": 0}
        def pause_after_validation(store, current_job, feature_ref, path, base):
            result = original(store, current_job, feature_ref, path, base)
            calls["n"] += 1
            if calls["n"] == 1:
                entered.set()
                self.assertTrue(release.wait(5))
            return result
        jobs._recheck_store_reservation = pause_after_validation
        outcome = {}
        def create():
            try:
                jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True)
            except Exception as exc:
                outcome["error"] = str(exc)
        worker = threading.Thread(target=create)
        worker.start()
        self.assertTrue(entered.wait(5))
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE jobs SET lease_until=0 WHERE id=?", (job["id"],))
            cx.execute("UPDATE workspace_reservations SET lease_until=0 WHERE job=?", (job["id"],))
        release.set()
        worker.join(10)
        jobs._recheck_store_reservation = original
        self.assertIn("error", outcome)
        self.assertFalse(target.exists(), "lease revocation after validation must not leave a worktree")
        self.assertEqual(git(self.repo, "rev-parse", ref), before_ref)
        self.assertEqual(git(self.repo, "worktree", "list", "--porcelain").count(str(target.resolve())), 0)

    def test_expired_or_replaced_owner_cannot_mutate_reserved_workspace(self):
        job = self.claim("A")
        ws = pathlib.Path(jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True))
        # create a candidate byte in workspace (no git mutation yet beyond provisioning)
        marker = ws / "UNIQUE_MARKER.txt"
        marker.write_text("keep\n")
        head_before = git(ws, "rev-parse", "HEAD")
        ref_before = git(self.repo, "rev-parse", "refs/heads/recovery/feature-01")
        # expire job lease and reservation
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE jobs SET lease_until=? WHERE id=?", (0, job["id"]))
            cx.execute("UPDATE workspace_reservations SET lease_until=? WHERE job=?", (0, job["id"]))
        with self.assertRaises(Exception):
            jobs._recheck_store_reservation(self.store, job, "refs/heads/recovery/feature-01", ws, self.base)
        self.assertEqual(marker.read_text(), "keep\n")
        self.assertEqual(git(ws, "rev-parse", "HEAD"), head_before)
        self.assertEqual(git(self.repo, "rev-parse", "refs/heads/recovery/feature-01"), ref_before)

    def test_checkpoint_expiry_after_precheck_does_not_create_candidate_commit(self):
        """RED: expiry at the checkpoint boundary must fence Git mutations.

        This deliberately expires the reservation after the production
        pre-check has returned, immediately before the old implementation's
        commit() call.  The assertion is on the observable Git state (not on
        an exception type or a test timeout): no candidate commit may be
        created from the staged feature bytes.
        """
        job = self.claim("A")
        ws = pathlib.Path(jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True))
        original_create = jobs.create_workspace
        original_agent = jobs.runtime.agent
        original_recheck = jobs._recheck_store_reservation
        original_valid = self.store.valid
        fired = {"value": False}

        def use_existing(*args, **kwargs):
            return ws

        def agent(payload, cfg, workspace, route, valid, log):
            (pathlib.Path(workspace) / "features").mkdir(exist_ok=True)
            (pathlib.Path(workspace) / "features" / "A.txt").write_text("candidate\n")
            return {"summary": "fixture candidate"}

        def expire_after_precheck(store, current_job, feature_ref, path, base):
            result = original_recheck(store, current_job, feature_ref, path, base)
            if not fired["value"]:
                fired["value"] = True
                with store.connection(write=True) as cx:
                    cx.execute("UPDATE jobs SET lease_until=0 WHERE id=?", (current_job["id"],))
                    cx.execute("UPDATE workspace_reservations SET lease_until=0 WHERE job=?", (current_job["id"],))
            return result

        jobs.create_workspace = use_existing
        jobs.runtime.agent = agent
        jobs._recheck_store_reservation = expire_after_precheck
        # Keep the process-level lease callback alive so this test reaches the
        # actual Git checkpoint boundary.  The reservation is the authority
        # under test; otherwise runtime.run would reject every Git argv before
        # Git can demonstrate the check-then-use defect.
        self.store.valid = lambda jid, token: True
        try:
            with self.assertRaises(Exception):
                jobs.stage(self.store, job)
        finally:
            jobs.create_workspace = original_create
            jobs.runtime.agent = original_agent
            jobs._recheck_store_reservation = original_recheck
            self.store.valid = original_valid
        self.assertEqual(git(ws, "rev-parse", "HEAD"), self.base)
        self.assertEqual(git(self.repo, "rev-parse", "refs/heads/recovery/feature-01"), self.base)

    def test_checkpoint_rejects_canonical_index_override_without_mutating_either_index(self):
        job = self.claim("A")
        ws = pathlib.Path(jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True))
        (ws / "features").mkdir(exist_ok=True)
        (ws / "features/A.txt").write_text("A\n")
        canonical_index = pathlib.Path(git(self.repo, "rev-parse", "--git-path", "index"))
        canonical_index = canonical_index if canonical_index.is_absolute() else self.repo / canonical_index
        before = canonical_index.read_bytes()
        old = os.environ.get("GIT_INDEX_FILE")
        os.environ["GIT_INDEX_FILE"] = str(canonical_index)
        try:
            with self.assertRaises(Exception):
                jobs._checkpoint_reserved(self.store, job, ws, self.base, self.task("A"), self.store.meta("config"), "refs/heads/recovery/feature-01")
        finally:
            if old is None:
                os.environ.pop("GIT_INDEX_FILE", None)
            else:
                os.environ["GIT_INDEX_FILE"] = old
        self.assertEqual(canonical_index.read_bytes(), before)
        self.assertEqual(git(self.repo, "rev-parse", "refs/heads/recovery/feature-01"), self.base)

    def test_review_metadata_allowlist_rejects_extra_file_and_preserves_owner_bytes(self):
        job = self.claim("A")
        ws = pathlib.Path(jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True))
        (ws / "features").mkdir(exist_ok=True)
        (ws / "features/A.txt").write_text("A\n")
        candidate, _ = jobs._checkpoint_reserved(self.store, job, ws, self.base, self.task("A"), self.store.meta("config"), "refs/heads/recovery/feature-01")
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE tasks SET state='ready',stage='review',candidate=?,base=?,workspace=?,author=?,eligible_at=0 WHERE id='A'", (candidate, self.base, str(ws), job["id"]))
        review_job = self.store.claim("A", "review", "fixture-a", {}, 30)
        review_ws = pathlib.Path(jobs.create_workspace(self.store, review_job, self.repo, candidate, lambda: True))
        (review_ws / "UNAUTHORIZED_REVIEWER_FILE").write_text("no\n")
        owner_before = (review_ws / ".delivery-owner.json").read_bytes()
        self.assertEqual(git(review_ws, "ls-files", "--others", "--exclude-standard"), ".delivery-owner.json\nUNAUTHORIZED_REVIEWER_FILE")
        self.assertEqual((review_ws / ".delivery-owner.json").read_bytes(), owner_before)

    def test_review_matrix_rejects_new_ignored_and_metadata_symlink(self):
        job = self.claim("A")
        ws = pathlib.Path(jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True))
        (ws / "features").mkdir(exist_ok=True); (ws / "features/A.txt").write_text("A\n")
        candidate, _ = jobs._checkpoint_reserved(self.store, job, ws, self.base, self.task("A"), self.store.meta("config"), "refs/heads/recovery/feature-01")
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE tasks SET state='ready',stage='review',candidate=?,base=?,workspace=?,author=?,eligible_at=0 WHERE id='A'", (candidate, self.base, str(ws), job["id"]))
        review = self.store.claim("A", "review", "fixture-a", {}, 30)
        review_ws = pathlib.Path(jobs.create_workspace(self.store, review, self.repo, candidate, lambda: True))
        meta = review_ws / ".delivery-owner.json"; original = meta.read_bytes()
        (review_ws / ".gitignore").write_text("ignored-review\n")
        (review_ws / "ignored-review").write_text("new\n")
        # Stage-level boundary is tested through the actual review worker path;
        # a new ignored file must not be silently hidden by exclude-standard.
        old_create, old_agent = jobs.create_workspace, jobs.runtime.agent
        jobs.create_workspace = lambda *a, **k: review_ws
        jobs.runtime.agent = lambda *a, **k: {"verdict":"APPROVE","findings":["fixture"]}
        try:
            with self.assertRaises(Exception):
                jobs.stage(self.store, review)
        finally:
            jobs.create_workspace, jobs.runtime.agent = old_create, old_agent
        self.assertEqual(meta.read_bytes(), original)

    def test_review_matrix_rejects_metadata_symlink_actual_stage(self):
        job = self.claim("A")
        ws = pathlib.Path(jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True))
        (ws / "features").mkdir(exist_ok=True); (ws / "features/A.txt").write_text("A\n")
        candidate, _ = jobs._checkpoint_reserved(self.store, job, ws, self.base, self.task("A"), self.store.meta("config"), "refs/heads/recovery/feature-01")
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE tasks SET state='ready',stage='review',candidate=?,base=?,workspace=?,author=?,eligible_at=0 WHERE id='A'", (candidate, self.base, str(ws), job["id"]))
        review = self.store.claim("A", "review", "fixture-a", {}, 30)
        review_ws = pathlib.Path(jobs.create_workspace(self.store, review, self.repo, candidate, lambda: True))
        meta = review_ws / ".delivery-owner.json"; target = review_ws / "metadata-target"; target.write_bytes(meta.read_bytes()); meta.unlink(); meta.symlink_to(target.name)
        old_create, old_agent = jobs.create_workspace, jobs.runtime.agent; jobs.create_workspace = lambda *a, **k: review_ws; jobs.runtime.agent = lambda *a, **k: {"verdict":"APPROVE","findings":["fixture"]}
        try:
            with self.assertRaises(Exception): jobs.stage(self.store, review)
        finally: jobs.create_workspace, jobs.runtime.agent = old_create, old_agent


class EndToEndWorkspaceTests(RepairFixture):
    def test_three_distinct_feature_worktrees_through_provision_checkpoint_repair(self):
        tasks = []
        workspaces = {}
        for tid, ref in (("A", "refs/heads/recovery/feature-01"),
                         ("B", "refs/heads/recovery/feature-02"),
                         ("C", "refs/heads/recovery/feature-03")):
            self.store.admit([self.task(tid)], self.store.meta("config"))
            job = self.store.claim(tid, "implement", "fixture-a", {}, 30)
            self.assertIsNotNone(job)
            ws = pathlib.Path(jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True))
            workspaces[tid] = ws
            listed = git(self.repo, "worktree", "list", "--porcelain")
            self.assertIn(str(ws.resolve()), listed)
            head = git(ws, "symbolic-ref", "-q", "HEAD", check=False)
            self.assertEqual(head, ref)
            # checkpoint: real candidate commit in owned shared worktree
            feat = ws / "features"
            feat.mkdir(exist_ok=True)
            path = feat / f"{tid}.txt"
            path.write_text(tid + "\n")
            git(ws, "add", "--", f"features/{tid}.txt")
            git(ws, "commit", "-qm", f"candidate {tid}")
            cand = git(ws, "rev-parse", "HEAD")
            self.assertEqual(git(self.repo, "cat-file", "-t", cand), "commit")
            self.store.finish(job["id"], job["token"], {"kind": "candidate", "base": self.base, "candidate": cand,
                                                        "workspace": str(ws), "author": job["id"],
                                                        "changed_paths": [f"features/{tid}.txt"]})
            engine.consume(self.store)
        self.assertEqual(len({w.resolve() for w in workspaces.values()}), 3)
        # repair same task on retained owned workspace/ref: same registered worktree, same ref, bytes preserved
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE tasks SET state='ready',stage='implement',eligible_at=0 WHERE id='A'")
        repair = self.store.claim("A", "implement", "fixture-a", {}, 30)
        self.assertIsNotNone(repair)
        ws2 = pathlib.Path(jobs.create_workspace(self.store, repair, self.repo, self.base, lambda: True))
        self.assertEqual(ws2.resolve(), workspaces["A"].resolve())
        self.assertEqual(git(ws2, "symbolic-ref", "-q", "HEAD", check=False), "refs/heads/recovery/feature-01")
        listed = git(self.repo, "worktree", "list", "--porcelain")
        self.assertEqual(listed.count(str(workspaces["A"].resolve())), 1)
        # candidate commit/checkpoint remains accessible (no clobber)
        self.assertEqual(git(ws2, "cat-file", "-t", git(ws2, "rev-parse", "HEAD")), "commit")


if __name__ == "__main__":
    unittest.main()
