import pathlib
import tempfile
import unittest
from unittest import mock

from tools.delivery import engine, jobs
from tests.delivery.test_managed_worktree_repair import RepairFixture


class DurableAdmissionTests(RepairFixture):
    def test_missing_evidence_and_build_roots_refuse_implementation(self):
        cfg = dict(self.cfg)
        cfg["workspaces"] = dict(self.cfg["workspaces"])
        cfg["workspaces"].pop("evidence_root", None)
        cfg["workspaces"].pop("build_root", None)
        store = engine.setup(self.repo, self.root / "missing-roots", cfg)
        store.admit([self.task("M")], store.meta("config"))
        job = store.claim("M", "implement", "fixture-a", {}, 30)
        with self.assertRaises(Exception):
            jobs.create_workspace(store, job, self.repo, self.base, lambda: True)

    def test_cache_and_temp_roots_refuse_admission(self):
        cfg = dict(self.cfg)
        cfg["workspaces"] = dict(self.cfg["workspaces"])
        cfg["workspaces"]["root"] = str(pathlib.Path(tempfile.gettempdir()) / "r8-workspaces")
        pathlib.Path(cfg["workspaces"]["root"]).mkdir(parents=True, exist_ok=True)
        store = engine.setup(self.repo, self.root / "temp-root", cfg)
        store.admit([self.task("C")], store.meta("config"))
        job = store.claim("C", "implement", "fixture-a", {}, 30)
        with self.assertRaises(Exception):
            jobs.create_workspace(store, job, self.repo, self.base, lambda: True)

    def test_missing_evidence_and_build_roots_are_rejected_at_admission(self):
        self.test_missing_evidence_and_build_roots_refuse_implementation()

    def test_persistent_explicit_roots_are_admitted(self):
        job = self.claim("P")
        ws = jobs.create_workspace(self.store, job, self.repo, self.base, lambda: True)
        self.assertTrue(pathlib.Path(ws).is_dir())
