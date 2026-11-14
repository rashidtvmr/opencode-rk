import hashlib
import pathlib
import tempfile
import unittest

from tools.delivery import jobs


class RetainedAuthorReentryTests(unittest.TestCase):
    def test_existing_retained_manifest_requires_exact_authorized_bytes(self):
        root = pathlib.Path(tempfile.mkdtemp(prefix="retained-reentry-"))
        target = root / "tools" / "delivery" / "jobs.py"
        target.parent.mkdir(parents=True)
        target.write_text("owned\n")
        package = {"workspace": str(root), "common_git_dir": str(root / ".git"),
                   "source_head": "a" * 40, "feature_ref": "refs/heads/recovery/core",
                   "files": {"tools/delivery/jobs.py": hashlib.sha256(target.read_bytes()).hexdigest()}}
        # The helper must fail closed before any reentry mutation when the path
        # is not a registered Git worktree, preserving the owned bytes.
        before = target.read_bytes()
        self.assertFalse(jobs._retained_manifest_matches(root, package))
        self.assertEqual(target.read_bytes(), before)

    def test_custody_manifest_must_cover_all_owned_files(self):
        root = pathlib.Path(tempfile.mkdtemp(prefix="retained-schema-"))
        raw = {"id": "RET", "goal": "retain owned workspace safely", "source": "fixture",
               "paths": ["tools/delivery/jobs.py"],
               "retained_package": {"workspace": str(root), "base": "a" * 40,
                   "source_head": "a" * 40, "common_git_dir": str(root / ".git"),
                   "feature_ref": "refs/heads/recovery/core",
                   "files": {"tools/delivery/jobs.py": "0" * 64}, "custody": {}},
               "checks": [{"id": "x", "argv": ["python3", "-c", "print('x')"], "required_output": ["x"]}]}
        from tools.delivery import model
        with self.assertRaises(ValueError):
            model.task(raw)


if __name__ == "__main__":
    unittest.main()
