import hashlib
import pathlib
import tempfile
import subprocess
import unittest

from tools.delivery import jobs, model
from tools.delivery.runtime import Failure


class PinnedRedFixtureTests(unittest.TestCase):
    def setUp(self):
        self.root = pathlib.Path(tempfile.mkdtemp(prefix="pinned-red-"))
        self.fixture = self.root / "tests" / "fixtures" / "red_probe.py"
        self.fixture.parent.mkdir(parents=True)
        self.fixture.write_text("raise SystemExit('EXPECTED_RED')\n")
        self.base = "a" * 40
        self.candidate = "b" * 40
        self.auth = {"task_id": "PIN-1", "base": self.base, "candidate": self.candidate,
                     "expires_at": 4102444800, "fixture_sha256": hashlib.sha256(self.fixture.read_bytes()).hexdigest(),
                     "fixture_path": "tests/fixtures/red_probe.py", "argv": ["python3", "{fixture}"],
                     "required_output": ["EXPECTED_RED"], "target_path": "crates/cli/src/native_view_chat.rs",
                     "module_name": "fixed_msg003_fixture", "declaration": "#[cfg(test)] #[path=\"safe_new_fixture.rs\"] mod fixed_msg003_fixture;"}
        self.task = {"id": "PIN-1"}

    def test_owner_manifest_resolves_fixture_and_never_uses_task_red_command(self):
        result = jobs._pinned_red_fixture(self.task, self.candidate, self.base, self.root,
                                           {"pinned_red_fixture_authorization": self.auth})
        self.assertEqual(result["argv"], ["python3", str(self.fixture)])
        self.assertEqual(result["required_output"], ["EXPECTED_RED"])

    def test_wrong_revision_and_hash_deny_before_any_command(self):
        with self.assertRaises(Failure):
            jobs._pinned_red_fixture(self.task, "c" * 40, self.base, self.root,
                                     {"pinned_red_fixture_authorization": self.auth})
        self.fixture.write_text("tampered\n")
        with self.assertRaises(Failure):
            jobs._pinned_red_fixture(self.task, self.candidate, self.base, self.root,
                                     {"pinned_red_fixture_authorization": self.auth})

    def test_task_schema_rejects_unsafe_fixture_path(self):
        raw = {"id": "PIN-1", "goal": "bounded pinned fixture behavior", "source": "fixture guard",
               "paths": ["tools/delivery/jobs.py"], "checks": [{"id": "x", "argv": ["python3", "-c", "print('x')"], "required_output": ["x"]}],
               "pinned_red_fixture": dict(self.auth, fixture_path="../escape.py")}
        with self.assertRaises(ValueError):
            model.task(raw)

    def test_expired_authorization_denies_without_fixture_access(self):
        with self.assertRaises(Failure):
            jobs._pinned_red_fixture(self.task, self.candidate, self.base, self.root,
                                     {"pinned_red_fixture_authorization": dict(self.auth, expires_at=1)})

    def test_injection_preserves_prefix_and_executes_real_rust_test_failure(self):
        target = self.root / self.auth["target_path"]
        target.parent.mkdir(parents=True, exist_ok=True)
        original = b"pub fn production() {}\n"
        target.write_bytes(original)
        auth = dict(self.auth, production_files={self.auth["target_path"]: hashlib.sha256(original).hexdigest()},
                    fixture_path="safe_new_fixture.rs")
        fixture = self.root / "reviewed-fixture.rs"
        fixture.parent.mkdir(parents=True, exist_ok=True)
        fixture.write_text("#[test]\nfn msg003_tool_call_probe() { assert!(false, \"EXPECTED_RED\"); }\n")
        auth["fixture_path"] = "crates/cli/src/safe_new_fixture.rs"
        auth["declaration"] = '#[cfg(test)] #[path="safe_new_fixture.rs"] mod fixed_msg003_fixture;'
        auth["fixture_sha256"] = hashlib.sha256(fixture.read_bytes()).hexdigest()
        auth["fixture_source"] = str(fixture)
        auth["fixture_source_sha256"] = auth["fixture_sha256"]
        probe = jobs._prepare_pinned_red_workspace({"id": "PIN-1"}, self.candidate, self.base,
            self.root, self.root, {"pinned_red_fixture_authorization": auth})
        injected = target.read_bytes()
        self.assertTrue(injected.startswith(original))
        self.assertIn(b"safe_new_fixture.rs", injected)
        rustc = __import__("shutil").which("rustc")
        if not rustc:
            self.skipTest("rustc unavailable")
        import subprocess
        binary = self.root / "msg003-red"
        compile_result = subprocess.run([rustc, "--test", str(target), "-o", str(binary)], capture_output=True, text=True)
        self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
        run = subprocess.run([str(binary), "--exact", "fixed_msg003_fixture::msg003_tool_call_probe"], capture_output=True, text=True)
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("test result: FAILED", run.stdout + run.stderr)

    def test_actual_checks_runner_accepts_distinct_base_candidate_and_rejects_compile_red(self):
        root = pathlib.Path(tempfile.mkdtemp(prefix="pinned-runner-"))
        repo = root / "repo"; repo.mkdir()
        def g(*args, cwd=repo):
            return subprocess.check_output(["git", *args], cwd=cwd, text=True).strip()
        g("init", "-q", "-b", "main-v2"); g("config", "user.name", "fixture"); g("config", "user.email", "fixture@invalid")
        (repo / "Cargo.toml").write_text("[package]\nname='runner_fixture'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='src/lib.rs'\n")
        (repo / ".gitignore").write_text("target/\nCargo.lock\n")
        (repo / "src").mkdir()
        (repo / "src/lib.rs").write_text("pub mod native_view_chat;\n")
        target = repo / "src/native_view_chat.rs"
        target.write_text("pub fn production() { }\n")
        g("add", "."); g("commit", "-qm", "base"); base = g("rev-parse", "HEAD")
        g("branch", "candidate", base)
        candidate = root / "candidate"; baseline = root / "baseline"
        g("worktree", "add", "-q", str(candidate), "candidate")
        (candidate / "src/native_view_chat.rs").write_text("pub fn production() { let _candidate = 1; }\n")
        g("add", ".", cwd=candidate); g("commit", "-qm", "candidate", cwd=candidate); candidate_sha = g("rev-parse", "HEAD", cwd=candidate)
        g("worktree", "add", "-q", "--detach", str(baseline), base)
        fixture = root / "fixture.rs"
        fixture.write_text("use super::*;\n#[test]\nfn actual_red_probe() { assert!(false, \"typed ToolCall pending warning\"); }\n")
        auth = {"task_id":"PIN-RUN", "base":base, "candidate":candidate_sha, "expires_at":4102444800,
                "fixture_sha256":hashlib.sha256(fixture.read_bytes()).hexdigest(), "fixture_path":"src/fixture.rs",
                "fixture_source":str(fixture), "fixture_source_sha256":hashlib.sha256(fixture.read_bytes()).hexdigest(),
                "argv":["cargo","test","--offline","--manifest-path","Cargo.toml","--lib"],
                "required_output":["test result: FAILED", "typed ToolCall pending warning"],
                "target_path":"src/native_view_chat.rs", "module_name":"fixture", "declaration":"#[cfg(test)] #[path=\"fixture.rs\"] mod fixture;",
                "base_production_files":{"src/native_view_chat.rs":hashlib.sha256(target.read_bytes()).hexdigest()},
                "candidate_production_files":{"src/native_view_chat.rs":hashlib.sha256((candidate/'src/native_view_chat.rs').read_bytes()).hexdigest()}}
        cfg={"pinned_red_fixture_authorization":auth,"max_output_bytes":2*1024*1024,"full_checks":[],"post_merge_checks":[]}
        probe, allowed = jobs._prepare_pinned_red_workspace({"id":"PIN-RUN"}, candidate_sha, base, candidate, baseline, cfg)
        probe["argv"]=["cargo","test","--offline","--manifest-path",str(baseline/"Cargo.toml"),"--lib"]
        red = jobs.checks(jobs.Git(baseline), [probe], cfg, lambda: True, root/"logs", expect_failure=True, cache_root=root/"cache", allow_mutation=allowed)
        self.assertEqual(red[0]["returncode"], 101)
        compile_fixture = root / "compile.rs"
        compile_fixture.write_text("#[test]\nfn compile_error() { let _ = ; }\n")
        bad = dict(probe, argv=["rustc", "--test", str(compile_fixture), "-o", str(root/"bad")], required_output=["error"])
        with self.assertRaises(Failure):
            jobs.checks(jobs.Git(baseline), [bad], cfg, lambda: True, root/"compile-logs", expect_failure=True, cache_root=root/"cache", allow_mutation=allowed)
        jobs._verify_pinned_red_workspace({"id":"PIN-RUN"}, candidate_sha, base, candidate, baseline, cfg)
        self.assertTrue((baseline/"src/fixture.rs").is_file())

    def test_task_fixture_source_round_trip_and_managed_owner_metadata_guards(self):
        source = self.root / "reviewed.rs"
        source.write_text("#[test]\nfn reviewed() {}\n")
        raw = {"id": "PIN-TASK", "goal": "round trip owner fixture metadata", "source": "reviewed manifest",
               "paths": ["tools/delivery/jobs.py"], "checks": [{"id": "x", "argv": ["python3", "-c", "print('ok')"], "required_output": ["ok"]}],
               "pinned_red_fixture": dict(self.auth, task_id="PIN-TASK", fixture_source=str(source),
                   fixture_source_sha256=hashlib.sha256(source.read_bytes()).hexdigest())}
        normalized = model.task(raw)
        self.assertEqual(normalized["pinned_red_fixture"]["fixture_source"], str(source.resolve()))
        self.assertEqual(normalized["pinned_red_fixture"]["fixture_source_sha256"], hashlib.sha256(source.read_bytes()).hexdigest())
        repo = self.root / "metadata-repo"; repo.mkdir()
        subprocess.run(["git", "init", "-q", "-b", "main-v2"], cwd=repo, check=True)
        subprocess.run(["git", "config", "user.name", "fixture"], cwd=repo, check=True)
        subprocess.run(["git", "config", "user.email", "fixture@invalid"], cwd=repo, check=True)
        (repo / "file.txt").write_text("base\n")
        subprocess.run(["git", "add", "."], cwd=repo, check=True); subprocess.run(["git", "commit", "-qm", "base"], cwd=repo, check=True)
        owner = repo / ".delivery-owner.json"; owner.write_text('{"task":"T"}\n')
        cfg = {"max_output_bytes": 65536, "full_checks": [], "post_merge_checks": []}
        self.assertTrue(jobs.checks(jobs.Git(repo), [{"id":"ok","argv":["python3","-c","print('ok')"],"required_output":["ok"],"timeout":30}], cfg, lambda: True, self.root/"owner-ok"))
        mutate = "from pathlib import Path; Path('.delivery-owner.json').write_text('changed')"
        with self.assertRaises(Failure):
            jobs.checks(jobs.Git(repo), [{"id":"mutate","argv":["python3","-c",mutate],"required_output":[],"timeout":30}], cfg, lambda: True, self.root/"owner-mut")
        owner.write_text('{"task":"T"}\n')
        stage = "import subprocess; subprocess.run(['git','add','.delivery-owner.json'],check=True)"
        with self.assertRaises(Failure):
            jobs.checks(jobs.Git(repo), [{"id":"stage","argv":["python3","-c",stage],"required_output":[],"timeout":30}], cfg, lambda: True, self.root/"owner-stage")
        subprocess.run(["git", "reset", "-q", ".delivery-owner.json"], cwd=repo, check=True)
        owner.unlink(); owner.symlink_to("missing-owner")
        with self.assertRaisesRegex(Failure, "not a regular file"):
            jobs.checks(jobs.Git(repo), [{"id":"symlink","argv":["python3","-c","print('ok')"],"required_output":["ok"],"timeout":30}], cfg, lambda: True, self.root/"owner-link")

    def test_task_expiry_rejects_nonfinite_values_without_changing_legacy_shape(self):
        base = {"id":"EXP", "goal":"finite pinned expiry validation", "source":"owner manifest",
                "paths":["tools/delivery/jobs.py"], "checks":[{"id":"x","argv":["python3","-c","print('ok')"],"required_output":["ok"]}],
                "pinned_red_fixture": dict(self.auth, task_id="EXP")}
        for value in (float("nan"), float("inf"), "1e999"):
            with self.assertRaises(ValueError):
                model.task(dict(base, pinned_red_fixture=dict(base["pinned_red_fixture"], expires_at=value)))


if __name__ == "__main__":
    unittest.main()
