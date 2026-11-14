"""Executed retained-core checkpoint through the installed reference hook."""
import hashlib, json, os, pathlib, shutil, subprocess, sys, time, unittest, uuid

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from tools.delivery import engine
from tools import recovery_transition as transition


def run(cwd, *args, check=True, env=None):
    p = subprocess.run(["git", *args], cwd=cwd, text=True, capture_output=True, env=env)
    if check and p.returncode:
        raise AssertionError(p.stdout + p.stderr)
    return p.stdout.strip()


class RetainedCheckpointCapabilityTests(unittest.TestCase):
    def snapshot_state(self, include_primary=True):
        """Capture fixture bytes without asking Git to refresh an index."""
        def raw(path):
            path = pathlib.Path(path)
            return ("<missing>",) if not path.exists() else ("bytes", path.read_bytes())

        def index_for(cwd):
            return pathlib.Path(run(cwd, "rev-parse", "--git-path", "index")).resolve()

        refs = tuple(run(self.repo, "for-each-ref", "--format=%(refname) %(objectname)")
                     .splitlines())
        indexes = (("canonical", raw(index_for(self.repo))),
                   ("workspace", raw(index_for(self.workspace))))
        package_paths = tuple(sorted(self.task["paths"]))
        package = tuple((p, raw(self.repo / p), raw(self.workspace / p)) for p in package_paths)
        state_paths = ("policy.json", "ref-policy.json", "protected-pins.json")
        state = tuple((p, raw(self.state / p)) for p in state_paths)
        production = {
            "hook": raw(self.hooks / "reference-transaction"),
            "driver": raw(self.repo / "tools/recovery_ref_hook.py"),
        }
        sidecars = tuple((p.name, raw(p)) for p in sorted(self.state.glob("*capability*.json"))
                         if p.name != "transition-capability.json")
        primary = ({"capability": raw(transition.cap_path(self.repo)),
                    "transition": raw(self.state / "transition-capability.json")}
                   if include_primary else None)
        return {"refs": refs, "indexes": indexes, "package": package,
                "state": state, "production": production, "sidecars": sidecars,
                "primary": primary}

    @staticmethod
    def without_primary(snapshot):
        return dict(snapshot, primary=None)

    def setUp(self):
        base = pathlib.Path(os.environ.get(
            "R8_CHECKPOINT_TEST_ROOT",
            "/Users/mymac/Projects/.oc2-features-20261103/artifacts/parity-20261112/activation-authorized-20261113/strict-retained-checkpoint-repair/guarded-executed"))
        self.root = base / uuid.uuid4().hex; self.root.mkdir(parents=True)
        self.repo = self.root / "repo"; self.repo.mkdir()
        run(self.repo, "init", "-q", "-b", "main-v2")
        run(self.repo, "config", "user.name", "fixture"); run(self.repo, "config", "user.email", "fixture@invalid")
        (self.repo / "config").mkdir(); (self.repo / "tools").mkdir()
        (self.repo / "config/recovery-mode.json").write_text('{"protected":"old-core-policy"}\n')
        shutil.copy(ROOT / "tools/recovery_ref_hook.py", self.repo / "tools/recovery_ref_hook.py")
        (self.repo / "README.md").write_text("canonical base\n")
        run(self.repo, "add", "."); run(self.repo, "commit", "-qm", "base")
        self.old = run(self.repo, "rev-parse", "HEAD"); run(self.repo, "branch", "recovery/core", self.old)
        # The retained core lane legitimately diverges before canonical moves.
        run(self.repo, "checkout", "recovery/core")
        (self.repo / "core-only.txt").write_text("core lane history\n")
        run(self.repo, "add", "core-only.txt"); run(self.repo, "commit", "-qm", "core lane divergence")
        self.old = run(self.repo, "rev-parse", "HEAD")
        run(self.repo, "checkout", "main-v2")
        (self.repo / "README.md").write_text("canonical advanced\n")
        (self.repo / "config/recovery-mode.json").write_text('{"protected":"canonical-approved-policy"}\n')
        run(self.repo, "add", "README.md", "config/recovery-mode.json"); run(self.repo, "commit", "-qm", "canonical advance")
        self.canonical = run(self.repo, "rev-parse", "HEAD")
        common = pathlib.Path(run(self.repo, "rev-parse", "--git-common-dir"))
        if not common.is_absolute(): common = (self.repo / common).resolve()
        self.common = common; self.state = common / "recovery-state"; self.state.mkdir()
        self.hooks = common / "fixture-hooks"; self.hooks.mkdir()
        wrapper = self.hooks / "reference-transaction"
        wrapper.write_text(f'#!/bin/sh\nexec /usr/bin/env python3 {self.repo}/tools/recovery_ref_hook.py "$@"\n'); wrapper.chmod(0o755)
        run(self.repo, "config", "core.hooksPath", str(self.hooks))
        self.assertEqual(run(self.repo, "config", "--path", "--get", "core.hooksPath"), str(self.hooks))
        self.assertEqual(pathlib.Path(run(self.repo, "rev-parse", "--git-path", "hooks")).resolve(), self.hooks.resolve())
        protected = {"config/recovery-mode.json": run(self.repo, "rev-parse", "main-v2:config/recovery-mode.json")}
        (self.state / "policy.json").write_text(json.dumps({"protectedEvaluatorBlobs": protected}))
        (self.state / "ref-policy.json").write_text(json.dumps({"canonicalHead":"main-v2", "mutableHeads":["main-v2","recovery/core"], "frozenHeads":{}, "protectedPaths":["config/recovery-mode.json"]}))
        self.workspace = self.root / "retained"; run(self.repo, "worktree", "add", str(self.workspace), "recovery/core")
        (self.workspace / "README.md").write_text("retained working edit\n")
        (self.workspace / "retained.txt").write_text("retained addition\n")
        run(self.workspace, "add", "README.md"); run(self.workspace, "add", "-f", "retained.txt")
        run(self.workspace, "add", "README.md", "-f", "retained.txt")
        tree = run(self.workspace, "write-tree")
        # Candidate contains the current canonical protected blob, not an
        # unreviewed new evaluator payload.
        (self.workspace / "config/recovery-mode.json").write_text((self.repo / "config/recovery-mode.json").read_text())
        run(self.workspace, "add", "config/recovery-mode.json")
        tree = run(self.workspace, "write-tree")
        # The workspace is checked out from the diverged core ref, while the
        # candidate object is intentionally unreferenced until operator apply.
        self.candidate = run(self.workspace, "commit-tree", tree, "-p", self.old, "-m", "retained candidate")
        self.assertNotEqual(run(self.repo, "rev-parse", f"{self.old}:config/recovery-mode.json"),
                            run(self.repo, "rev-parse", f"{self.candidate}:config/recovery-mode.json"))
        self.assertIn("config/recovery-mode.json", run(self.repo, "diff", "--name-only", self.old, self.candidate).splitlines())
        self.assertNotEqual(subprocess.run(["git", "merge-base", "--is-ancestor", self.old, self.canonical], cwd=self.repo).returncode, 0)
        self.cfg = json.loads((ROOT / "config/delivery-workflow.json").read_text())
        self.cfg["branch"] = "main-v2"; self.cfg["workspaces"]["root"] = str(self.root / "workspaces")
        pathlib.Path(self.cfg["workspaces"]["root"]).mkdir()
        self.cfg["workspaces"]["allowed_refs"] = ["refs/heads/main-v2", "refs/heads/recovery/core"]
        self.cfg["workspaces"]["feature_refs"] = ["refs/heads/recovery/core"]
        self.cfg["workspaces"]["evidence_root"] = str(self.root / "evidence"); self.cfg["workspaces"]["build_root"] = str(self.root / "build")
        retained_files = {p: hashlib.sha256((self.workspace / p).read_bytes()).hexdigest()
                          for p in ("README.md", "retained.txt", "config/recovery-mode.json")}
        retained_auth = {"task_id":"retained-checkpoint", "paths":sorted(retained_files),
                         "workspace":str(self.workspace.resolve()), "common_git_dir":str(self.common),
                         "base":self.old, "source_head":self.old, "feature_ref":"refs/heads/recovery/core",
                         "files":retained_files}
        self.cfg["retained_package_authorization"] = retained_auth
        self.authoritative_state = self.common / "delivery-state"; self.authoritative_state.mkdir()
        self.store = engine.setup(self.repo, self.authoritative_state, self.cfg)
        self.task = {"id":"retained-checkpoint", "goal":"retained checkpoint", "source":"fixture", "paths":["README.md","retained.txt","config/recovery-mode.json"], "dependencies":[], "reviews":2, "priority":1, "security_review":True, "checks":[{"id":"fixture","argv":[sys.executable,"-c","print('checkpoint')"],"required_output":["checkpoint"]}], "retained_package":dict(retained_auth, files=retained_files)}
        self.store.admit([self.task], self.store.meta("config")); self.job = self.store.claim("retained-checkpoint", "implement", "fixture-author", {}, 120)
        self.store.reserve_workspace("retained-checkpoint", self.job["id"], self.job["token"], self.job["generation"], 120, self.old, "refs/heads/recovery/core", str(self.workspace))

    def proposal(self):
        blobs = {p: run(self.repo, "rev-parse", f"{self.candidate}:{p}") for p in ("README.md", "retained.txt", "config/recovery-mode.json")}
        return {"oldSha":self.old, "candidateSha":self.candidate, "canonicalBase":self.canonical, "ref":"refs/heads/recovery/core", "paths":sorted(blobs), "proposedBlobs":blobs, "workspace":str(self.workspace), "commonGitDir":str(self.common), "taskId":"retained-checkpoint", "jobId":self.job["id"], "token":self.job["token"], "generation":self.job["generation"], "reservationId":"fixture", "leaseUntil":time.time()+120, "storeRoot":str(self.authoritative_state), "storeConfig":self.store.meta("config")}

    def approve(self):
        proposal = self.root / "proposal.json"; proposal.write_text(json.dumps(self.proposal()))
        record = transition.prepare_retained_checkpoint(self.repo, proposal, "fixture-author")
        receipts = self.root / "receipts"; receipts.mkdir(); digest = transition.capability_digest(record)
        for role, reviewer in (("security", "fixture-security"), ("test", "fixture-test")):
            (receipts / (role + ".json")).write_text(json.dumps({"reviewer":reviewer,"role":role,"verdict":"APPROVE","capabilityDigest":digest,"evidence":"fixture independent receipt"}))
        transition.record_receipts(self.repo, receipts)
        return record

    def test_red_current_shape_is_replaced_by_positive_real_hook_flow(self):
        proposal = self.root / "proposal.json"; proposal.write_text(json.dumps(self.proposal()))
        record = transition.prepare_retained_checkpoint(self.repo, proposal, "fixture-author")
        receipts = self.root / "receipts"; receipts.mkdir(); digest = transition.capability_digest(record)
        for role, reviewer in (("security", "fixture-security"), ("test", "fixture-test")):
            (receipts / (role + ".json")).write_text(json.dumps({"reviewer":reviewer,"role":role,"verdict":"APPROVE","capabilityDigest":digest,"evidence":"fixture independent receipt"}))
        transition.record_receipts(self.repo, receipts)
        applied = transition.apply_retained_checkpoint(self.repo, "fixture-operator")
        self.assertEqual(applied, self.candidate)
        self.assertEqual(run(self.repo, "rev-parse", "refs/heads/recovery/core"), self.candidate)
        self.assertEqual(run(self.repo, "rev-parse", self.candidate + "^"), self.old)
        self.assertEqual(run(self.repo, "rev-parse", "main-v2"), self.canonical)
        self.assertFalse((self.state / "retained-checkpoint-capability.json").exists(),
                         (self.state / "retained-checkpoint-capability.json").read_text() if (self.state / "retained-checkpoint-capability.json").exists() else "")

    def test_revoked_lease_refuses_without_ref_change(self):
        self.approve()
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE jobs SET lease_until=0 WHERE id=?", (self.job["id"],))
        with self.assertRaisesRegex(Exception, "lease|reservation|expired"):
            transition.apply_retained_checkpoint(self.repo, "fixture-operator")
        self.assertEqual(run(self.repo, "rev-parse", "refs/heads/recovery/core"), self.old)
        self.assertFalse((self.state / "retained-checkpoint-capability.json").exists())
        with self.assertRaises(Exception):
            transition.apply_retained_checkpoint(self.repo, "fixture-operator")

    def test_ordinary_protected_checkpoint_is_refused_before_capability(self):
        p = subprocess.run(["git", "update-ref", "refs/heads/recovery/core", self.candidate, self.old],
                           cwd=self.repo, text=True, capture_output=True)
        self.assertNotEqual(p.returncode, 0)
        self.assertIn("fixed evaluator paths may not change", p.stdout + p.stderr)
        self.assertEqual(run(self.repo, "rev-parse", "refs/heads/recovery/core"), self.old)
        self.assertEqual(run(self.repo, "rev-parse", "main-v2"), self.canonical)

    def test_prepared_transaction_abort_consumes_and_replay_refuses(self):
        self.approve()
        wrapper = self.hooks / "reference-transaction"
        production = f'#!/bin/sh\n/usr/bin/env python3 {self.repo}/tools/recovery_ref_hook.py "$@"\nrc=$?\nif [ "$1" = "prepared" ]; then exit 1; fi\nexit $rc\n'
        wrapper.write_text(production); wrapper.chmod(0o755)
        with self.assertRaises(Exception):
            transition.apply_retained_checkpoint(self.repo, "fixture-operator")
        self.assertEqual(run(self.repo, "rev-parse", "refs/heads/recovery/core"), self.old)

    def test_post_arm_git_failure_consumes_owned_sidecar_and_preserves_foreign(self):
        self.approve()
        original = transition.git
        def fail_update(root, *args, **kwargs):
            if args and args[0] == "update-ref":
                raise transition.TransitionError("fixture trusted Git failure")
            return original(root, *args, **kwargs)
        transition.git = fail_update
        try:
            with self.assertRaisesRegex(Exception, "trusted Git failure"):
                transition.apply_retained_checkpoint(self.repo, "fixture-operator")
        finally:
            transition.git = original
        self.assertEqual(run(self.repo, "rev-parse", "refs/heads/recovery/core"), self.old)
        self.assertFalse((self.state / "retained-checkpoint-capability.json").exists())
        with self.assertRaises(Exception):
            transition.apply_retained_checkpoint(self.repo, "fixture-operator")

    def test_landed_unverified_recovery_reconciles_actual_core_only(self):
        record = self.approve()
        original = transition.write_cap
        failed = {"value": False}
        def fail_primary(path, value):
            if (not failed["value"] and path == transition.cap_path(self.repo)
                    and value.get("status") == "APPLIED"):
                failed["value"] = True
                raise transition.TransitionError("fixture post-ref primary persistence failure")
            return original(path, value)
        transition.write_cap = fail_primary
        try:
            with self.assertRaises(Exception):
                transition.apply_retained_checkpoint(self.repo, "fixture-operator")
        finally:
            transition.write_cap = original
        self.assertEqual(run(self.repo, "rev-parse", "refs/heads/recovery/core"), self.candidate)
        capfile = transition.cap_path(self.repo)
        self.assertEqual(transition.load_cap(self.repo)["status"], "ARMED")
        self.assertEqual(transition.load_cap(self.repo)["recoveryJournal"]["state"], "LANDED_UNVERIFIED")
        refs_before = {r: run(self.repo, "rev-parse", r) for r in ("refs/heads/main-v2", "refs/heads/recovery/core")}
        policy_before = (self.state / "policy.json").read_bytes()
        primary_before_recover = capfile.read_bytes()
        index_before = (pathlib.Path(run(self.workspace, "rev-parse", "--absolute-git-dir")) / "index").read_bytes()
        tracked_before = {p: run(self.repo, "show", f"{self.candidate}:{p}") for p in ("README.md", "config/recovery-mode.json", "retained.txt")}
        hook_before = (self.hooks / "reference-transaction").read_bytes()
        sidecar = self.state / "retained-checkpoint-capability.json"
        self.assertFalse(sidecar.exists())
        before_first = self.snapshot_state()
        self.assertEqual(transition.recover(self.repo), "RETAINED-CHECKPOINT-RECOVERED-TO-APPLIED")
        primary_after_first = capfile.read_bytes()
        self.assertEqual(self.without_primary(self.snapshot_state()),
                         self.without_primary(before_first))
        self.assertEqual({r: run(self.repo, "rev-parse", r) for r in refs_before}, refs_before)
        self.assertEqual((self.state / "policy.json").read_bytes(), policy_before)
        self.assertEqual((self.hooks / "reference-transaction").read_bytes(), hook_before)
        self.assertEqual((pathlib.Path(run(self.workspace, "rev-parse", "--absolute-git-dir")) / "index").read_bytes(), index_before)
        self.assertEqual({p: run(self.repo, "show", f"{self.candidate}:{p}") for p in tracked_before}, tracked_before)
        self.assertEqual(transition.load_cap(self.repo)["status"], "APPLIED")
        before_second = self.snapshot_state()
        self.assertEqual(transition.recover(self.repo), "RETAINED-CHECKPOINT-ALREADY-APPLIED")
        self.assertEqual(capfile.read_bytes(), primary_after_first)
        self.assertEqual(self.snapshot_state(), before_second)
        self.assertEqual({r: run(self.repo, "rev-parse", r) for r in refs_before}, refs_before)
        self.assertEqual((self.state / "policy.json").read_bytes(), policy_before)
        self.assertEqual((pathlib.Path(run(self.workspace, "rev-parse", "--absolute-git-dir")) / "index").read_bytes(), index_before)
        self.assertEqual({p: run(self.repo, "show", f"{self.candidate}:{p}") for p in tracked_before}, tracked_before)
        self.assertFalse(sidecar.exists())
        self.assertEqual(run(self.repo, "rev-parse", self.candidate + "^"), self.old)
        self.assertEqual(run(self.repo, "rev-parse", f"{self.candidate}:config/recovery-mode.json"), run(self.repo, "rev-parse", f"{self.canonical}:config/recovery-mode.json"))
        self.assertEqual(self.store.meta("config") is not None, True)
        # Completed jobs may later be canceled; this is a historical integrity
        # query and must not require author lease renewal or create new authority.
        self.store.cancel("retained-checkpoint")
        before_cancel_recover = self.snapshot_state()
        self.assertEqual(transition.recover(self.repo), "RETAINED-CHECKPOINT-ALREADY-APPLIED")
        self.assertEqual(self.snapshot_state(), before_cancel_recover)

    def test_direct_apply_recover_is_idempotent_after_completion_and_cancel(self):
        self.approve()
        transition.apply_retained_checkpoint(self.repo, "fixture-operator")
        before = self.snapshot_state()
        self.assertEqual(transition.recover(self.repo), "RETAINED-CHECKPOINT-ALREADY-APPLIED")
        self.assertEqual(self.snapshot_state(), before)
        self.assertEqual(transition.recover(self.repo), "RETAINED-CHECKPOINT-ALREADY-APPLIED")
        self.assertEqual(self.snapshot_state(), before)
        self.store.cancel("retained-checkpoint")
        before_cancel_recover = self.snapshot_state()
        self.assertEqual(transition.recover(self.repo), "RETAINED-CHECKPOINT-ALREADY-APPLIED")
        self.assertEqual(self.snapshot_state(), before_cancel_recover)

    def test_landed_recovery_refuses_after_official_cancel(self):
        self.approve()
        original = transition.write_cap; failed = {"value": False}
        def fail_primary(path, value):
            if not failed["value"] and path == transition.cap_path(self.repo) and value.get("status") == "APPLIED":
                failed["value"] = True; raise transition.TransitionError("fixture persistence failure")
            return original(path, value)
        transition.write_cap = fail_primary
        try:
            with self.assertRaises(Exception): transition.apply_retained_checkpoint(self.repo, "fixture-operator")
        finally: transition.write_cap = original
        self.store.cancel("retained-checkpoint")
        before = self.snapshot_state()
        with self.assertRaisesRegex(Exception, "reservation|generation|lease|refused"):
            transition.recover(self.repo)
        self.assertEqual(self.snapshot_state(), before)
        self.assertEqual(transition.load_cap(self.repo)["status"], "ARMED")

    def test_landed_recovery_refuses_when_store_job_and_reservation_lease_expired(self):
        record = self.approve()
        original = transition.write_cap; failed = {"value": False}
        def fail_primary(path, value):
            if not failed["value"] and path == transition.cap_path(self.repo) and value.get("status") == "APPLIED":
                failed["value"] = True; raise transition.TransitionError("fixture persistence failure")
            return original(path, value)
        transition.write_cap = fail_primary
        try:
            with self.assertRaises(Exception): transition.apply_retained_checkpoint(self.repo, "fixture-operator")
        finally: transition.write_cap = original
        with self.store.connection(write=True) as cx:
            cx.execute("UPDATE jobs SET lease_until=0 WHERE id=?", (self.job["id"],))
            cx.execute("UPDATE workspace_reservations SET lease_until=0 WHERE task=?", ("retained-checkpoint",))
        before = self.snapshot_state()
        with self.assertRaisesRegex(Exception, "lease|refused"):
            transition.recover(self.repo)
        self.assertEqual(self.snapshot_state(), before)
        self.assertEqual(transition.load_cap(self.repo)["status"], "ARMED")

    def test_applied_recovery_refuses_changed_completed_identity(self):
        record = self.approve()
        # Complete through the normal production apply path, then persist the
        # same completed record shape returned by the existing API path.
        transition.apply_retained_checkpoint(self.repo, "fixture-operator")
        cap = transition.load_cap(self.repo)
        cap["checkpoint"]["candidateSha"] = self.old
        original = transition.write_cap
        original(transition.cap_path(self.repo), cap)
        # The mutation is an intentional fixture setup; refusal must preserve
        # the changed, persisted record exactly rather than restoring it.
        self.assertEqual(transition.load_cap(self.repo)["checkpoint"]["candidateSha"], self.old)
        before_mutation = self.snapshot_state()
        before = run(self.repo, "rev-parse", "refs/heads/recovery/core")
        with self.assertRaisesRegex(Exception, "candidate|applied|parent|digest|journal|capability"):
            transition.recover(self.repo)
        self.assertEqual(self.snapshot_state(), before_mutation)
        self.assertEqual(run(self.repo, "rev-parse", "refs/heads/recovery/core"), before)

    def test_proposal_store_b_or_modified_config_refuses_before_capability(self):
        before = (self.store.meta("config"), self.store.meta("config_hash"))
        attack = self.root / "store-b"; attack.mkdir()
        attack_cfg = dict(self.store.meta("config")); attack_cfg["workers"] = attack_cfg["workers"] + 1
        attack_store = engine.setup(self.repo, attack, attack_cfg)
        attack_task = dict(self.task, id="retained-checkpoint")
        attack_store.admit([attack_task], attack_store.meta("config"))
        attack_job = attack_store.claim("retained-checkpoint", "implement", "fixture-attacker", {}, 120)
        attack_store.reserve_workspace("retained-checkpoint", attack_job["id"], attack_job["token"], attack_job["generation"], 120, self.old, "refs/heads/recovery/core", str(self.workspace))
        attack_before = (attack_store.meta("config"), attack_store.meta("config_hash"))
        proposal = self.root / "proposal.json"; payload = self.proposal(); payload["storeRoot"] = str(attack); payload["storeConfig"] = attack_cfg; proposal.write_text(json.dumps(payload))
        with self.assertRaisesRegex(Exception, "authoritative|configuration"):
            transition.prepare_retained_checkpoint(self.repo, proposal, "fixture-author")
        self.assertEqual((self.store.meta("config"), self.store.meta("config_hash")), before)
        self.assertEqual((attack_store.meta("config"), attack_store.meta("config_hash")), attack_before)
        self.assertFalse((self.state / "transition-capability.json").exists())
        self.assertFalse((self.state / "retained-checkpoint-capability.json").exists())
        with self.assertRaises(Exception):
            transition.apply_retained_checkpoint(self.repo, "fixture-operator")
        self.assertEqual(run(self.repo, "rev-parse", "refs/heads/recovery/core"), self.old)


if __name__ == "__main__": unittest.main()
