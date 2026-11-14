"""RED/GREEN coverage for the narrowly supported original-hook pin command."""
import hashlib
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest
import importlib.util
import shutil
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("transition", ROOT / "tools/recovery_transition.py")
transition = importlib.util.module_from_spec(SPEC); SPEC.loader.exec_module(transition)


class OriginalHookPinTests(unittest.TestCase):
    def setUp(self):
        self.root = pathlib.Path(tempfile.mkdtemp(prefix="r8-pin-")).resolve()
        self.repo = self.root / "repo"; self.repo.mkdir()
        subprocess.check_call(["git", "init", "-q", "-b", "main-v2"], cwd=self.repo)
        subprocess.check_call(["git", "config", "user.name", "Pin"], cwd=self.repo)
        subprocess.check_call(["git", "config", "user.email", "pin@invalid"], cwd=self.repo)
        (self.repo / "config").mkdir(); (self.repo / "tools").mkdir(); (self.repo / "recovery").mkdir()
        shutil.copy(ROOT / "config/recovery-mode.json", self.repo / "config/recovery-mode.json")
        cfg = json.loads((self.repo / "config/recovery-mode.json").read_text())
        cfg["approvedRecoveryWorktrees"] = {"main-v2": str(self.repo)}
        (self.repo / "config/recovery-mode.json").write_text(json.dumps(cfg))
        self.driver = self.repo / "tools/recovery_ref_hook.py"
        shutil.copy(ROOT / "tools/recovery_ref_hook.py", self.driver)
        shutil.copy(ROOT / "tools/recovery_transition.py", self.repo / "tools/recovery_transition.py")
        shutil.copy(ROOT / "tools/recovery_guard.py", self.repo / "tools/recovery_guard.py")
        shutil.copy(ROOT / "tools/recovery_state.py", self.repo / "tools/recovery_state.py")
        (self.repo / "recovery/failures.json").write_text('{"failures": []}')
        (self.repo / "README").write_text("pin fixture\n")
        subprocess.check_call(["git", "add", "."], cwd=self.repo)
        subprocess.check_call(["git", "commit", "-qm", "base"], cwd=self.repo)
        common = pathlib.Path(subprocess.check_output(["git", "rev-parse", "--git-common-dir"], cwd=self.repo, text=True).strip())
        self.common = common if common.is_absolute() else (self.repo / common).resolve()
        self.state = self.common / "recovery-state"; self.state.mkdir()
        self.hooks = self.common / "hooks"; self.hooks.mkdir(exist_ok=True)
        self.hook = self.hooks / "reference-transaction"
        self.hook.write_text("#!/bin/sh\nexec /usr/bin/env python3 " + str(self.driver) + " \"$@\"\n")
        self.hook.chmod(0o755)
        subprocess.check_call(["git", "config", "core.hooksPath", str(self.hooks)], cwd=self.repo)
        token = self.state / "canonical-write.token"; token.write_text("synthetic-token")
        token.chmod(0o600)
        self.policy = self.state / "policy.json"
        self.policy.write_text(json.dumps({
            "protectedEvaluatorBlobs": {},
            "referenceHookSha256": hashlib.sha256(self.hook.read_bytes()).hexdigest(),
            "referenceHookDriverSha256": hashlib.sha256(self.driver.read_bytes()).hexdigest(),
        }))
        self.ref_policy = self.state / "ref-policy.json"
        self.ref_policy.write_text(json.dumps({
            "canonicalHead": "main-v2", "mutableHeads": ["main-v2"],
            "frozenHeads": {}, "protectedPaths": [],
            "canonicalWriteTokenSha256": hashlib.sha256(b"synthetic-token").hexdigest(),
        }))
        for name, data in (("meta.json", {"stateRevision": 1}),
                           ("failures.json", {"queueRevision": 1, "failures": []}),
                           ("gates.json", {"stateRevision": 1, "gates": []}),
                           ("salvage-index.json", {"stateRevision": 1, "queries": {}})):
            (self.state / name).write_text(json.dumps(data))

    def run_pin(self):
        return subprocess.run([sys.executable, str(ROOT / "tools/recovery_transition.py"),
                               "pin-original-hook", str(self.repo), "pin-operator"],
                              cwd=str(self.repo), text=True, capture_output=True)

    def install_capability(self, **changes):
        base = subprocess.check_output(["git", "rev-parse", "main-v2"], cwd=self.repo, text=True).strip()
        driver = self.driver.read_bytes(); wrapper = self.hook.read_bytes()
        record = {
            "schemaVersion": 1, "kind": "bootstrap-controller", "capabilityId": "ui-phase-transition-v2-" + "a" * 16,
            "status": "PENDING", "author": "author", "baseSha": base, "canonicalHead": "main-v2",
            "allowedPaths": transition.ALLOWED_PATHS, "proposedBlobs": {p: "1" * 40 for p in transition.ALLOWED_PATHS},
            "authorizedObserverBlobs": {}, "originalProtectedEvaluatorBlobs": {},
            "expiresAt": "2999-01-01T00:00:00+00:00", "approvals": [],
            "pinPlan": {"baseSha": base, "hookPath": "reference-transaction",
                        "wrapperSha256": hashlib.sha256(wrapper).hexdigest(),
                        "driverPath": "tools/recovery_ref_hook.py",
                        "driverSha256": hashlib.sha256(driver).hexdigest(),
                        "driverGitBlob": subprocess.check_output(["git", "rev-parse", "HEAD:tools/recovery_ref_hook.py"], cwd=self.repo, text=True).strip(),
                        "pinnedPath": str(self.hooks / "pinned-drivers" / "original_recovery_ref_hook.py"),
                        "newWrapperSha256": hashlib.sha256(("#!/bin/sh\nexec /usr/bin/env python3 " + str(self.hooks / "pinned-drivers" / "original_recovery_ref_hook.py") + ' "$@"\n').encode()).hexdigest(),
                        "newDriverSha256": hashlib.sha256(driver).hexdigest()},
        }
        record.update(changes)
        digest = transition.capability_digest(record)
        record["approvals"] = [{"verdict": "APPROVE", "role": "security", "reviewer": "sec", "capabilityDigest": digest},
                                {"verdict": "APPROVE", "role": "test", "reviewer": "tester", "capabilityDigest": digest}]
        self.state.joinpath("transition-capability.json").write_text(json.dumps(record))

    def prepare_supported_pin(self):
        protected = {"recovery/failures.json": transition.git_blob_id(
            self.repo, (self.repo / "recovery/failures.json").read_bytes())}
        policy = json.loads(self.policy.read_text())
        policy["protectedEvaluatorBlobs"] = protected
        self.policy.write_text(json.dumps(policy))
        record = transition.prepare_bootstrap_repair(self.repo, self.repo, "fixture-author")
        receipts = self.root / "receipts"; receipts.mkdir()
        digest = transition.capability_digest(record)
        for reviewer, role in (("fixture-security", "security"), ("fixture-test", "test")):
            (receipts / (reviewer + ".json")).write_text(json.dumps({
                "reviewer": reviewer, "role": role, "verdict": "APPROVE",
                "capabilityDigest": digest, "evidence": "STRUCTURAL-FIXTURE-ONLY"}))
        transition.record_receipts(self.repo, receipts)
        return transition.load_cap(self.repo)

    def test_pin_original_hook_copies_driver_and_records_identity(self):
        self.install_capability()
        before = self.driver.read_bytes()
        proc = self.run_pin()
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        installed = self.hooks / "pinned-drivers" / "original_recovery_ref_hook.py"
        self.assertEqual(installed.read_bytes(), before)
        policy = json.loads(self.policy.read_text())
        self.assertEqual(policy["referenceHookDriverSha256"], hashlib.sha256(before).hexdigest())
        self.assertEqual(self.driver.read_bytes(), before)

    def test_operator_only_without_capability_has_no_effect(self):
        before = self.hook.read_bytes()
        proc = self.run_pin()
        self.assertNotEqual(proc.returncode, 0)
        self.assertEqual(self.hook.read_bytes(), before)

    def test_tampered_driver_is_rejected_without_effect(self):
        self.install_capability()
        self.driver.write_text("#!/usr/bin/env python3\nprint('tampered')\n")
        before = self.hook.read_bytes()
        proc = self.run_pin()
        self.assertNotEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertEqual(self.hook.read_bytes(), before)

    def test_supported_prepare_receipts_verify_and_pin_workflow(self):
        record = self.prepare_supported_pin()
        self.assertIsInstance(record.get("pinPlan"), dict)
        verify = subprocess.run([sys.executable, str(ROOT / "tools/recovery_transition.py"),
                                 "verify", str(self.repo)], cwd=self.repo,
                                text=True, capture_output=True)
        self.assertEqual(verify.returncode, 0, verify.stdout + verify.stderr)
        proc = self.run_pin()
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        pinned = transition.load_cap(self.repo)
        self.assertEqual(pinned.get("status"), "PINNED")
        self.assertNotIn("pinJournal", pinned)
        self.assertEqual(pinned["pinJournalCompleted"]["phase"], "COMPLETED")
        self.assertEqual(pinned["pinReceipt"]["driverGitBlob"], pinned["pinPlan"]["driverGitBlob"])

    def test_recover_rejects_external_wrapper_and_policy_bytes(self):
        self.prepare_supported_pin()
        cap = transition.load_cap(self.repo)
        cap["pinJournal"] = {"phase": "WRAPPER_INSTALLED", "baseSha": cap["baseSha"],
                              "oldWrapperSha256": hashlib.sha256(self.hook.read_bytes()).hexdigest(),
                              "newWrapperSha256": "a" * 64, "oldWrapperText": self.hook.read_text(),
                              "newPolicySha256": "b" * 64, "oldPolicyText": self.policy.read_text(),
                              "newDriverSha256": cap["pinPlan"]["newDriverSha256"]}
        self.state.joinpath("transition-capability.json").write_text(json.dumps(cap))
        self.hook.write_text("external\n")
        before_policy = self.policy.read_bytes()
        recovered = subprocess.run([sys.executable, str(ROOT / "tools/recovery_transition.py"),
                                    "recover", str(self.repo)], cwd=self.repo,
                                   text=True, capture_output=True)
        self.assertNotEqual(recovered.returncode, 0)
        self.assertEqual(self.policy.read_bytes(), before_policy)

    def test_fault_matrix_recovers_only_recorded_pin_states(self):
        """Exercise each real pin replacement boundary, then recover in a fresh process."""
        matrix = []
        for phase in ("driver-create", "after-wrapper", "policy-swap", "receipt"):
            # Each iteration gets a fresh authenticated capability produced by
            # the supported preparation/receipt path; no pinPlan is injected.
            self.setUp()
            self.prepare_supported_pin()
            old_wrapper = self.hook.read_bytes()
            old_policy = self.policy.read_bytes()
            old_driver = self.driver.read_bytes()
            old_token = (self.state / "canonical-write.token").read_bytes()
            old_head = subprocess.check_output(["git", "rev-parse", "main-v2"], cwd=self.repo, text=True).strip()
            old_map = json.loads(old_policy)["protectedEvaluatorBlobs"]
            original_replace = transition.os.replace
            original_write_cap = transition.write_cap
            replace_seen = {"driver": 0, "wrapper": 0, "policy": 0}
            cap_writes = {"count": 0}

            def replace_fault(src, dst):
                dst = pathlib.Path(dst)
                if dst == self.hooks / "pinned-drivers" / "original_recovery_ref_hook.py":
                    replace_seen["driver"] += 1
                    if phase == "driver-create":
                        raise OSError("injected driver-create boundary")
                if dst == self.hook:
                    replace_seen["wrapper"] += 1
                    result = original_replace(src, dst)
                    if phase == "after-wrapper":
                        raise OSError("injected after-wrapper boundary")
                    return result
                if dst == self.policy:
                    replace_seen["policy"] += 1
                    result = original_replace(src, dst)
                    if phase == "policy-swap":
                        raise OSError("injected policy-swap boundary")
                    return result
                return original_replace(src, dst)

            def write_cap_fault(path, record):
                cap_writes["count"] += 1
                if phase == "receipt" and cap_writes["count"] == 5:
                    raise OSError("injected final receipt boundary")
                return original_write_cap(path, record)

            with mock.patch.object(transition.os, "replace", side_effect=replace_fault), \
                 mock.patch.object(transition, "write_cap", side_effect=write_cap_fault):
                with self.assertRaises((OSError, transition.TransitionError)):
                    transition.pin_original_hook(self.repo, "fixture-operator")

            recovered = subprocess.run(
                [sys.executable, str(ROOT / "tools/recovery_transition.py"), "recover", str(self.repo)],
                cwd=self.repo, text=True, capture_output=True,
            )
            self.assertEqual(recovered.returncode, 0, recovered.stdout + recovered.stderr)
            again = subprocess.run(
                [sys.executable, str(ROOT / "tools/recovery_transition.py"), "recover", str(self.repo)],
                cwd=self.repo, text=True, capture_output=True,
            )
            self.assertEqual(again.returncode, 0, again.stdout + again.stderr)
            final_cap = transition.load_cap(self.repo)
            final_policy = self.policy.read_bytes()
            final_wrapper = self.hook.read_bytes()
            self.assertEqual((self.state / "canonical-write.token").read_bytes(), old_token)
            self.assertEqual(subprocess.check_output(["git", "rev-parse", "main-v2"], cwd=self.repo, text=True).strip(), old_head)
            self.assertEqual(json.loads(final_policy)["protectedEvaluatorBlobs"], old_map)
            self.assertEqual(self.driver.read_bytes(), old_driver)
            if phase in ("driver-create", "after-wrapper"):
                self.assertEqual(final_cap["status"], "PENDING")
                self.assertEqual(final_wrapper, old_wrapper)
                self.assertEqual(final_policy, old_policy)
            else:
                self.assertEqual(final_cap["status"], "PINNED")
                self.assertNotEqual(final_wrapper, old_wrapper)
                self.assertNotEqual(final_policy, old_policy)
                self.assertEqual(final_cap["pinReceipt"]["wrapperSha256"],
                                 hashlib.sha256(final_wrapper).hexdigest())
            matrix.append({"phase": phase, "recover_rc": recovered.returncode,
                           "second_recover_rc": again.returncode,
                           "status": final_cap["status"], "replace_seen": replace_seen,
                           "cap_writes": cap_writes["count"]})
            self.addCleanup(lambda: None)
        self.assertEqual([row["phase"] for row in matrix],
                         ["driver-create", "after-wrapper", "policy-swap", "receipt"])
        print("FAULT_MATRIX=" + json.dumps(matrix, sort_keys=True))

    def test_applied_protected_map_allows_only_authorized_landed_entries(self):
        record = self.prepare_supported_pin()
        record["status"] = "APPLIED"
        record["appliedSha"] = record["baseSha"]
        record["allowedPaths"] = ["tools/recovery_ref_hook.py"]
        record["proposedBlobs"] = {"tools/recovery_ref_hook.py": "a" * 40}
        original = dict(record["originalProtectedEvaluatorBlobs"])
        self.assertEqual(transition._expected_protected_map(record), original)
        # A protected entry is updated only when it is explicitly authorized.
        record["originalProtectedEvaluatorBlobs"]["tools/recovery_ref_hook.py"] = "b" * 40
        self.assertEqual(transition._expected_protected_map(record)["tools/recovery_ref_hook.py"], "a" * 40)
        record["proposedBlobs"]["unrelated"] = "c" * 40
        self.assertNotIn("unrelated", transition._expected_protected_map(record))

    def test_prepare_rejects_policy_mutation_at_lock_boundary(self):
        """Preparation must not publish a stale capability after capture."""
        for mutation_name in ("protected-map", "wrapper-policy-hash"):
            with self.subTest(mutation=mutation_name):
                self.setUp()
                protected = {"recovery/failures.json": transition.git_blob_id(
                    self.repo, (self.repo / "recovery/failures.json").read_bytes())}
                policy = json.loads(self.policy.read_text())
                policy["protectedEvaluatorBlobs"] = protected
                self.policy.write_text(json.dumps(policy))
                original_locked = transition.locked
                fired = {"value": False}

                def mutate_before_lock(path):
                    if not fired["value"] and pathlib.Path(path).name == "state.lock":
                        fired["value"] = True
                        changed = json.loads(self.policy.read_text())
                        if mutation_name == "protected-map":
                            changed["protectedEvaluatorBlobs"]["recovery/failures.json"] = "0" * 40
                        else:
                            changed["referenceHookSha256"] = "f" * 64
                        self.policy.write_text(json.dumps(changed, sort_keys=True) + "\n")
                    return original_locked(path)

                transition.locked = mutate_before_lock
                try:
                    with self.assertRaises(transition.TransitionError):
                        transition.prepare_bootstrap_repair(self.repo, self.repo, "race-author")
                finally:
                    transition.locked = original_locked
                self.assertTrue(fired["value"])
                self.assertFalse((self.state / "transition-capability.json").exists())

    def test_prepare_rejects_wrapper_or_driver_mutation_at_lock_boundary(self):
        """A valid captured producer snapshot cannot publish after file drift."""
        for mutation_name in ("wrapper-file", "driver-file"):
            with self.subTest(mutation=mutation_name):
                self.setUp()
                protected = {"recovery/failures.json": transition.git_blob_id(
                    self.repo, (self.repo / "recovery/failures.json").read_bytes())}
                policy = json.loads(self.policy.read_text())
                policy["protectedEvaluatorBlobs"] = protected
                self.policy.write_text(json.dumps(policy))
                original_locked = transition.locked
                fired = {"value": False}
                captured = {"plan": None}

                def mutate_before_lock(path):
                    if not fired["value"] and pathlib.Path(path).name == "state.lock":
                        fired["value"] = True
                        cap_plan = transition._capture_pin_plan(
                            self.repo, json.loads(self.policy.read_text()),
                            transition.git(self.repo, "rev-parse", "main-v2"))
                        captured["plan"] = cap_plan
                        target = self.hook if mutation_name == "wrapper-file" else self.driver
                        target.write_bytes(target.read_bytes() + b"# cooperative drift\n")
                    return original_locked(path)

                transition.locked = mutate_before_lock
                try:
                    with self.assertRaises(transition.TransitionError):
                        transition.prepare_bootstrap_repair(self.repo, self.repo, "file-race-author")
                finally:
                    transition.locked = original_locked
                self.assertTrue(fired["value"])
                self.assertIsInstance(captured["plan"], dict)
                self.assertEqual(captured["plan"]["baseSha"],
                                 transition.git(self.repo, "rev-parse", "main-v2"))
                self.assertFalse((self.state / "transition-capability.json").exists())

    def test_prepare_unchanged_control_still_emits_capability(self):
        protected = {"recovery/failures.json": transition.git_blob_id(
            self.repo, (self.repo / "recovery/failures.json").read_bytes())}
        policy = json.loads(self.policy.read_text())
        policy["protectedEvaluatorBlobs"] = protected
        self.policy.write_text(json.dumps(policy))
        record = transition.prepare_bootstrap_repair(self.repo, self.repo, "control-author")
        self.assertTrue((self.state / "transition-capability.json").exists())
        self.assertEqual(record["baseSha"], transition.git(self.repo, "rev-parse", "main-v2"))

    def _authentic_stage1_fixture(self):
        """Build the small real three-path stage-1 fixture used by the joined probe."""
        base_repo = pathlib.Path("/Users/mymac/Projects/opencode-rk-recovery-20261005")
        base = "d5dc6966ac7c5891092c9914ff848abf512281ed"
        repo = self.root / "authentic-stage1"; repo.mkdir()
        def show(rel, rev=base):
            return subprocess.check_output(["git", "-C", str(base_repo), "show", f"{rev}:{rel}"])
        subprocess.check_call(["git", "init", "-q", "-b", "main-v2"], cwd=repo)
        subprocess.check_call(["git", "config", "user.name", "stage1-fixture"], cwd=repo)
        subprocess.check_call(["git", "config", "user.email", "stage1-fixture@invalid"], cwd=repo)
        cfg = json.loads(show("config/recovery-mode.json"))
        (repo / "config").mkdir(); (repo / "tools").mkdir(); (repo / "recovery").mkdir()
        (repo / "config/recovery-mode.json").write_bytes(show("config/recovery-mode.json"))
        protected = list(cfg["evaluationPolicy"]["protectedEvaluatorPaths"])
        for rel in protected + [
            "tools/recovery_ref_hook.py", "tools/recovery_transition.py",
            "tools/recovery_state.py", "tools/recovery_guard.py",
        ]:
            dst = repo / rel; dst.parent.mkdir(parents=True, exist_ok=True); dst.write_bytes(show(rel))
        for rel in transition.OBSERVER_PATHS:
            dst = repo / rel; dst.parent.mkdir(parents=True, exist_ok=True); dst.write_bytes(show(rel))
        (repo / "README").write_text("authentic stage1 fixture\n")
        subprocess.check_call(["git", "add", "."], cwd=repo)
        subprocess.check_call(["git", "commit", "-qm", "base"], cwd=repo)
        common = pathlib.Path(subprocess.check_output(["git", "rev-parse", "--git-common-dir"], cwd=repo, text=True).strip())
        if not common.is_absolute(): common = (repo / common).resolve()
        state = common / "recovery-state"; state.mkdir(parents=True)
        hooks = common / "hooks"; hooks.mkdir(exist_ok=True)
        subprocess.check_call(["git", "config", "core.hooksPath", str(hooks)], cwd=repo)
        hook = hooks / "reference-transaction"
        driver = repo / "tools/recovery_ref_hook.py"
        hook.write_bytes(("#!/bin/sh\nexec /usr/bin/env python3 " + str(driver) + ' "$@"\n').encode()); hook.chmod(0o755)
        token = b"authentic-stage1-token"
        (state / "canonical-write.token").write_bytes(token); (state / "canonical-write.token").chmod(0o600)
        protected_map = {rel: subprocess.check_output(["git", "rev-parse", f"HEAD:{rel}"], cwd=repo, text=True).strip() for rel in protected}
        (state / "policy.json").write_text(json.dumps({
            "protectedEvaluatorBlobs": protected_map,
            "referenceHookSha256": hashlib.sha256(hook.read_bytes()).hexdigest(),
            "referenceHookDriverSha256": hashlib.sha256(driver.read_bytes()).hexdigest()}, sort_keys=True))
        (state / "ref-policy.json").write_text(json.dumps({
            "canonicalHead": "main-v2", "mutableHeads": ["main-v2"], "frozenHeads": {},
            "protectedPaths": protected, "canonicalWriteTokenSha256": hashlib.sha256(token).hexdigest()}))
        for name, data in (("meta.json", {"stateRevision": 1}), ("failures.json", {"queueRevision": 1, "failures": []}),
                           ("gates.json", {"stateRevision": 1, "gates": []}), ("salvage-index.json", {"stateRevision": 1, "queries": {}})):
            (state / name).write_text(json.dumps(data))
        proposal = self.root / "authentic-stage1-proposal"; proposal.mkdir()
        for rel in ("tools/recovery_ref_hook.py", "tools/recovery_transition.py", "tools/recovery_state.py"):
            dst = proposal / rel; dst.parent.mkdir(parents=True, exist_ok=True); dst.write_bytes((ROOT / rel).read_bytes())
        proposed_cfg = json.loads(show("config/recovery-mode.json"))
        proposed_cfg["transitionPolicy"] = json.loads((ROOT / "config/recovery-mode.json").read_text())["transitionPolicy"]
        proposed_cfg["transitionPolicy"]["laneSyncController"]["blob"] = transition.git_blob_id(repo, (proposal / "tools/recovery_state.py").read_bytes())
        (proposal / "config").mkdir(); (proposal / "config/recovery-mode.json").write_text(json.dumps(proposed_cfg, indent=2) + "\n")
        observer = self.root / "authentic-observer.json"
        observer.write_text(json.dumps({rel: subprocess.check_output(["git", "rev-parse", f"HEAD:{rel}"], cwd=repo, text=True).strip() for rel in transition.OBSERVER_PATHS}))
        return repo, state, hooks, hook, driver, proposal, observer, protected_map, token

    def test_authentic_applied_interstage_interrupt_recovery_is_not_noop(self):
        repo, state, hooks, hook, driver, proposal, observer, protected_map, token = self._authentic_stage1_fixture()
        cli = lambda cmd, *args: subprocess.run([sys.executable, str(ROOT / "tools/recovery_transition.py"), cmd, str(repo), *args], cwd=repo, text=True, capture_output=True)
        prepared = cli("prepare", str(proposal), str(observer))
        self.assertEqual(prepared.returncode, 0, prepared.stdout + prepared.stderr)
        cap = transition.load_cap(repo); receipts = self.root / "authentic-receipts"; receipts.mkdir()
        digest = transition.capability_digest(cap)
        for role in ("security", "test"):
            (receipts / (role + ".json")).write_text(json.dumps({"reviewer": "fixture-" + role, "role": role, "verdict": "APPROVE", "capabilityDigest": digest, "evidence": "STRUCTURAL"}))
        receipt_run = cli("record-receipts", str(receipts))
        self.assertEqual(receipt_run.returncode, 0, receipt_run.stdout + receipt_run.stderr)
        self.assertEqual(cli("verify").returncode, 0)
        pin_run = cli("pin-original-hook", "fixture-operator")
        self.assertEqual(pin_run.returncode, 0, pin_run.stdout + pin_run.stderr + "\nCAP=" + json.dumps(transition.load_cap(repo), sort_keys=True))
        self.assertEqual(cli("verify").returncode, 0)
        activated = cli("activate", "fixture-operator")
        self.assertEqual(activated.returncode, 0, activated.stdout + activated.stderr)
        cap = transition.load_cap(repo); self.assertEqual(cap["status"], "APPLIED")
        real_replace = transition.os.replace; fired = {"value": False}
        def fault(src, dst):
            result = real_replace(src, dst)
            if pathlib.Path(dst) == hook and not fired["value"]:
                fired["value"] = True; raise OSError("authentic interstage interruption")
            return result
        with mock.patch.object(transition.os, "replace", side_effect=fault):
            with self.assertRaises(OSError): transition.interstage_hook_refresh(repo, "fixture-refresh")
        before = transition.load_cap(repo); self.assertIn("interstageJournal", before)
        recovered = cli("recover")
        after = transition.load_cap(repo)
        self.assertEqual(recovered.returncode, 0, recovered.stdout + recovered.stderr)
        # Frozen production currently returns NO-ACTION and leaves the active
        # journal/partial wrapper; this assertion intentionally promotes that
        # authentic recovery defect as a permanent RED.
        self.assertNotIn("interstageJournal", after)
        self.assertIn("interstageReceipt", after)
        self.assertEqual(after["status"], "APPLIED")
        expected_post = dict(protected_map)
        for rel in after["allowedPaths"]:
            if rel in expected_post and rel in after["proposedBlobs"]:
                expected_post[rel] = after["proposedBlobs"][rel]
        self.assertEqual(json.loads((state / "policy.json").read_text())["protectedEvaluatorBlobs"], expected_post)
        self.assertEqual((state / "canonical-write.token").read_bytes(), token)


if __name__ == "__main__":
    unittest.main()
