"""Focused tests for the closed old-driver policy reconciliation operation."""
import hashlib
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest
from contextlib import contextmanager
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parents[2]
SPEC = __import__("importlib.util").util.spec_from_file_location("reconcile_transition", ROOT / "tools/recovery_transition.py")
rt = __import__("importlib.util").util.module_from_spec(SPEC); SPEC.loader.exec_module(rt)

OLD = "33134ce917b94326d7b38798aa2c4b5a5891899ff01774ae0d28f11893065eea"
NEW = "45722cb1a85a9a5396fd462411fd05a9a3ccc46e28ecc0318c8eb21e331f8a03"


class DriverPolicyReconciliationTests(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="driver-reconcile-")).resolve()
        self.repo = self.tmp / "repo"; self.repo.mkdir()
        self._git("init", "-q", "-b", "main-v2")
        self._git("config", "user.name", "reconciliation-fixture")
        self._git("config", "user.email", "reconciliation-fixture@invalid")
        (self.repo / "config").mkdir(); (self.repo / "tools").mkdir()
        (self.repo / "config/recovery-mode.json").write_text("{}\n")
        self.driver = self.repo / "tools/recovery_ref_hook.py"
        canonical = pathlib.Path("/Users/mymac/Projects/opencode-rk-recovery-20261005")
        self.driver.write_bytes(subprocess.check_output(["git", "-C", str(canonical), "show", "d5dc6966ac7c5891092c9914ff848abf512281ed:tools/recovery_ref_hook.py"]))
        self._git("add", "."); self._git("commit", "-qm", "base")
        common = pathlib.Path(self._git("rev-parse", "--git-common-dir"))
        if not common.is_absolute(): common = (self.repo / common).resolve()
        self.state = common / "recovery-state"; self.state.mkdir()
        self.hooks = common / "hooks"; self.hooks.mkdir(exist_ok=True)
        self.hook = self.hooks / "reference-transaction"
        self.hook.write_bytes(("#!/bin/sh\nexec /usr/bin/env python3 " + str(self.driver) + ' "$@"\n').encode())
        self.hook.chmod(0o755)
        self._git("config", "core.hooksPath", str(self.hooks))
        self.token = self.state / "canonical-write.token"; self.token.write_bytes(b"fixture-token"); self.token.chmod(0o600)
        self.refpolicy = self.state / "ref-policy.json"
        self.refpolicy.write_text(json.dumps({"canonicalHead":"main-v2", "mutableHeads":["main-v2"], "frozenHeads":{}, "protectedPaths":[], "canonicalWriteTokenSha256":hashlib.sha256(b"fixture-token").hexdigest()}))
        self.policy = self.state / "policy.json"
        self.protected = {"config/recovery-mode.json": self._git("rev-parse", "HEAD:config/recovery-mode.json")}
        self.policy.write_text(json.dumps({"schemaVersion":1, "protectedEvaluatorBlobs":self.protected,
            "referenceHookSha256":hashlib.sha256(self.hook.read_bytes()).hexdigest(),
            "referenceHookDriverSha256":OLD, "repinHistory":[]}, sort_keys=True))
        for name, value in (("meta.json", {"stateRevision":1}), ("failures.json", {"queueRevision":1,"failures":[]}),
                            ("gates.json", {"stateRevision":1,"gates":[]}), ("salvage-index.json", {"stateRevision":1,"queries":{}})):
            (self.state / name).write_text(json.dumps(value))

    def _git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.repo, text=True).strip()

    def _cli(self, command, *args):
        return subprocess.run([sys.executable, str(ROOT / "tools/recovery_transition.py"), command, str(self.repo), *args], cwd=self.repo, text=True, capture_output=True)

    def _prepare(self):
        p = self._cli("prepare-driver-policy-reconciliation")
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        return rt.load_cap(self.repo)

    def _receipts(self, cap, wrong_digest=None, self_review=False):
        d = self.tmp / "receipts"; d.mkdir(exist_ok=True)
        digest = wrong_digest or rt.capability_digest(cap)
        rows = [("security-reviewer", "security"), ("test-reviewer", "test")]
        if self_review: rows[0] = (cap["author"], "security")
        for reviewer, role in rows:
            (d / (role + ".json")).write_text(json.dumps({"reviewer":reviewer,"role":role,"verdict":"APPROVE","capabilityDigest":digest,"evidence":"STRUCTURAL-ONLY"}))
        return d

    def test_supported_reconcile_updates_only_driver_policy_identity(self):
        before_policy = self.policy.read_bytes(); before_hook = self.hook.read_bytes(); before_token = self.token.read_bytes(); before_ref = self.refpolicy.read_bytes(); before_head = self._git("rev-parse", "HEAD")
        cap = self._prepare(); receipts = self._receipts(cap)
        p = self._cli("record-receipts", str(receipts)); self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertEqual(self._cli("verify").returncode, 0)
        p = self._cli("reconcile-driver-policy", "fixture-operator"); self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        policy = json.loads(self.policy.read_text())
        self.assertEqual(policy["referenceHookDriverSha256"], NEW)
        self.assertEqual(policy["referenceHookSha256"], hashlib.sha256(before_hook).hexdigest())
        self.assertEqual(policy["protectedEvaluatorBlobs"], self.protected)
        self.assertEqual(self.hook.read_bytes(), before_hook); self.assertEqual(self.token.read_bytes(), before_token)
        self.assertEqual(self.refpolicy.read_bytes(), before_ref); self.assertEqual(self._git("rev-parse", "HEAD"), before_head)
        self.assertEqual(rt.load_cap(self.repo)["status"], "APPLIED")

    def test_missing_receipts_wrong_digest_and_self_approval_refuse_without_effect(self):
        for mode in ("missing", "wrong-digest", "self-approval"):
            with self.subTest(mode=mode):
                self.setUp(); cap = self._prepare(); before = self.policy.read_bytes()
                if mode == "missing": receipts = self.tmp / "missing"
                elif mode == "wrong-digest": receipts = self._receipts(cap, wrong_digest="0" * 64)
                else: receipts = self._receipts(cap, self_review=True)
                p = self._cli("record-receipts", str(receipts))
                self.assertNotEqual(p.returncode, 0)
                self.assertEqual(self.policy.read_bytes(), before)
                self.assertEqual(self._cli("reconcile-driver-policy", "fixture-operator").returncode, 1)
                self.assertEqual(self.policy.read_bytes(), before)

    def test_wrong_old_policy_hash_and_wrapper_hash_refuse_without_effect(self):
        for field in ("referenceHookDriverSha256", "referenceHookSha256"):
            with self.subTest(field=field):
                self.setUp(); cap = self._prepare(); receipts = self._receipts(cap)
                self.assertEqual(self._cli("record-receipts", str(receipts)).returncode, 0)
                policy = json.loads(self.policy.read_text()); policy[field] = "f" * 64; self.policy.write_text(json.dumps(policy))
                before = self.policy.read_bytes(); p = self._cli("reconcile-driver-policy", "fixture-operator")
                self.assertNotEqual(p.returncode, 0); self.assertEqual(self.policy.read_bytes(), before)

    def test_prepare_reconciliation_rejects_wrapper_and_driver_drift(self):
        for drift in ("wrapper", "driver"):
            with self.subTest(drift=drift):
                self.setUp()
                original = rt.locked
                fired = {"value": False}
                captured = {"plan": None}

                @contextmanager
                def boundary(path):
                    if not fired["value"] and pathlib.Path(path).name == "state.lock":
                        fired["value"] = True
                        captured["plan"] = {"base": self._git("rev-parse", "HEAD"),
                                            "wrapper": hashlib.sha256(self.hook.read_bytes()).hexdigest(),
                                            "driver": hashlib.sha256(self.driver.read_bytes()).hexdigest()}
                        target = self.hook if drift == "wrapper" else self.driver
                        target.write_bytes(target.read_bytes() + b"\n# cooperative drift\n")
                    with original(path):
                        yield

                rt.locked = boundary
                try:
                    with self.assertRaises(rt.TransitionError):
                        rt.prepare_driver_policy_reconciliation(self.repo, "race-author")
                finally:
                    rt.locked = original
                self.assertTrue(fired["value"])
                self.assertIsNotNone(captured["plan"])
                self.assertFalse((self.state / "transition-capability.json").exists())

    def test_prepare_reconciliation_unchanged_control_emits_plan(self):
        cap = self._prepare()
        self.assertIsInstance(cap["reconciliationPlan"], dict)
        self.assertEqual(cap["reconciliationPlan"]["oldDriverSha256"], OLD)
        self.assertEqual(cap["reconciliationPlan"]["newDriverSha256"], NEW)

    def test_prepare_history_binds_real_capability_id_and_created_at(self):
        cap = self._prepare()
        history = cap["reconciliationPlan"]["authorizedHistory"]
        self.assertEqual(history["capabilityId"], cap["capabilityId"])
        self.assertEqual(history["at"], cap["createdAt"])
        self.assertNotEqual(history["capabilityId"], "pending")

    def test_cancel_pending_reconciliation_then_archive(self):
        cap = self._prepare(); digest = rt.capability_digest(cap)
        p = self._cli("cancel-driver-policy-reconciliation", cap["capabilityId"], digest, "fixture-operator", "superseded")
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertEqual(rt.load_cap(self.repo)["status"], "REJECTED")
        self.assertEqual(self._cli("archive").returncode, 0)

    def test_reconcile_policy_replace_interruption_recovers_and_is_idempotent(self):
        cap = self._prepare(); receipts = self._receipts(cap)
        self.assertEqual(self._cli("record-receipts", str(receipts)).returncode, 0)
        before_policy = self.policy.read_bytes(); before_hook = self.hook.read_bytes()
        real_write = rt._write_policy_atomic; fired = {"value": False}

        def fault(path, updated):
            real_write(path, updated)
            fired["value"] = True
            raise OSError("injected after policy replacement")

        with mock.patch.object(rt, "_write_policy_atomic", side_effect=fault):
            with self.assertRaises(OSError):
                rt.reconcile_driver_policy(self.repo, "fixture-operator")
        self.assertTrue(fired["value"])
        interrupted = rt.load_cap(self.repo)
        self.assertEqual(interrupted["status"], "PENDING")
        self.assertIn("reconciliationJournal", interrupted)
        journal = interrupted["reconciliationJournal"]
        new_policy = self.policy.read_bytes()
        self.assertEqual(hashlib.sha256(new_policy).hexdigest(), journal["newPolicySha256"])
        self.assertNotEqual(new_policy, before_policy)

        recovered = subprocess.run([sys.executable, str(ROOT / "tools/recovery_transition.py"),
                                    "recover", str(self.repo)], cwd=self.repo,
                                   text=True, capture_output=True)
        self.assertEqual(recovered.returncode, 0, recovered.stdout + recovered.stderr)
        final = rt.load_cap(self.repo)
        self.assertEqual(final["status"], "APPLIED")
        self.assertNotIn("reconciliationJournal", final)
        self.assertIn("reconciliationJournalCompleted", final)
        self.assertEqual(final["reconciliationReceipt"]["newDriverSha256"], NEW)
        self.assertEqual(json.loads(self.policy.read_text())["referenceHookSha256"], hashlib.sha256(before_hook).hexdigest())
        again = subprocess.run([sys.executable, str(ROOT / "tools/recovery_transition.py"),
                                "recover", str(self.repo)], cwd=self.repo,
                               text=True, capture_output=True)
        self.assertEqual(again.returncode, 0, again.stdout + again.stderr)
        self.assertEqual(rt.load_cap(self.repo), final)

    def test_reconciliation_recovery_rejects_external_policy_bytes(self):
        cap = self._prepare(); receipts = self._receipts(cap)
        self.assertEqual(self._cli("record-receipts", str(receipts)).returncode, 0)
        real_write = rt._write_policy_atomic

        def fault(path, updated):
            real_write(path, updated)
            raise OSError("injected after policy replacement")

        with mock.patch.object(rt, "_write_policy_atomic", side_effect=fault):
            with self.assertRaises(OSError): rt.reconcile_driver_policy(self.repo, "fixture-operator")
        policy = json.loads(self.policy.read_text()); policy["foreignMutation"] = True
        self.policy.write_text(json.dumps(policy, sort_keys=True))
        external = self.policy.read_bytes(); cap_before = (self.state / "transition-capability.json").read_bytes()
        recovered = subprocess.run([sys.executable, str(ROOT / "tools/recovery_transition.py"),
                                    "recover", str(self.repo)], cwd=self.repo,
                                   text=True, capture_output=True)
        self.assertNotEqual(recovered.returncode, 0, recovered.stdout + recovered.stderr)
        self.assertEqual(self.policy.read_bytes(), external)
        self.assertEqual((self.state / "transition-capability.json").read_bytes(), cap_before)

    def test_reconcile_rejects_wrapper_or_driver_drift_after_receipts(self):
        for drift in ("wrapper", "driver"):
            with self.subTest(drift=drift):
                self.setUp(); cap = self._prepare(); receipts = self._receipts(cap)
                self.assertEqual(self._cli("record-receipts", str(receipts)).returncode, 0)
                target = self.hook if drift == "wrapper" else self.driver
                before_policy = self.policy.read_bytes()
                target.write_bytes(target.read_bytes() + b"\n# post-receipt drift\n")
                p = self._cli("reconcile-driver-policy", "fixture-operator")
                self.assertNotEqual(p.returncode, 0, p.stdout + p.stderr)
                self.assertEqual(self.policy.read_bytes(), before_policy)

    def test_recovery_rejects_policy_and_journal_tampering(self):
        cap = self._prepare(); receipts = self._receipts(cap)
        self.assertEqual(self._cli("record-receipts", str(receipts)).returncode, 0)
        real_write = rt._write_policy_atomic
        def fault(path, updated):
            real_write(path, updated); raise OSError("after policy replacement")
        with mock.patch.object(rt, "_write_policy_atomic", side_effect=fault):
            with self.assertRaises(OSError): rt.reconcile_driver_policy(self.repo, "fixture-operator")
        policy = json.loads(self.policy.read_text()); policy["unapprovedField"] = "foreign"
        self.policy.write_text(json.dumps(policy, sort_keys=True))
        record = rt.load_cap(self.repo)
        record["reconciliationJournal"]["newPolicySha256"] = hashlib.sha256(self.policy.read_bytes()).hexdigest()
        (self.state / "transition-capability.json").write_text(json.dumps(record, sort_keys=True))
        before_policy = self.policy.read_bytes(); before_cap = (self.state / "transition-capability.json").read_bytes()
        recovered = subprocess.run([sys.executable, str(ROOT / "tools/recovery_transition.py"), "recover", str(self.repo)], cwd=self.repo, text=True, capture_output=True)
        self.assertNotEqual(recovered.returncode, 0)
        self.assertEqual(self.policy.read_bytes(), before_policy)
        self.assertEqual((self.state / "transition-capability.json").read_bytes(), before_cap)

    def test_recovery_rejects_substituted_old_policy_hash_and_unknown_phase(self):
        cap = self._prepare(); receipts = self._receipts(cap)
        self.assertEqual(self._cli("record-receipts", str(receipts)).returncode, 0)
        real_write = rt._write_policy_atomic
        def fault(path, updated):
            real_write(path, updated); raise OSError("after policy replacement")
        with mock.patch.object(rt, "_write_policy_atomic", side_effect=fault):
            with self.assertRaises(OSError): rt.reconcile_driver_policy(self.repo, "fixture-operator")
        record = rt.load_cap(self.repo)
        record["reconciliationJournal"]["oldPolicySha256"] = "0" * 64
        (self.state / "transition-capability.json").write_text(json.dumps(record, sort_keys=True))
        before_policy = self.policy.read_bytes(); before_cap = (self.state / "transition-capability.json").read_bytes()
        recovered = subprocess.run([sys.executable, str(ROOT / "tools/recovery_transition.py"), "recover", str(self.repo)], cwd=self.repo, text=True, capture_output=True)
        self.assertNotEqual(recovered.returncode, 0)
        self.assertEqual(self.policy.read_bytes(), before_policy)
        self.assertEqual((self.state / "transition-capability.json").read_bytes(), before_cap)
        record["reconciliationJournal"]["oldPolicySha256"] = record["reconciliationPlan"]["policySha256"]
        record["reconciliationJournal"]["phase"] = "UNKNOWN"
        (self.state / "transition-capability.json").write_text(json.dumps(record, sort_keys=True))
        recovered = subprocess.run([sys.executable, str(ROOT / "tools/recovery_transition.py"), "recover", str(self.repo)], cwd=self.repo, text=True, capture_output=True)
        self.assertNotEqual(recovered.returncode, 0)
        self.assertEqual(self.policy.read_bytes(), before_policy)

    def test_reconciliation_digest_binds_immutable_plan_but_not_runtime_fields(self):
        cap = self._prepare()
        before = rt.capability_digest(cap)
        mutated = json.loads(json.dumps(cap))
        mutated["reconciliationPlan"]["newPolicySha256"] = "f" * 64
        mutated["reconciliationJournal"] = {"phase": "POLICY_PREPARED", "newPolicySha256": "f" * 64}
        self.assertEqual(rt.capability_digest(mutated), before)
        for field in ("newDriverSha256", "oldDriverSha256", "canonicalDriverBlob", "wrapperSha256", "policySha256"):
            changed = json.loads(json.dumps(cap))
            changed["reconciliationPlan"][field] = "0" * (64 if "Sha" in field else 40)
            self.assertNotEqual(rt.capability_digest(changed), before, field)


if __name__ == "__main__":
    unittest.main()
