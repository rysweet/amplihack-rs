#!/usr/bin/env python3
"""Exercise recipe pipelines with real Git output larger than a pipe buffer."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest


RECIPES = Path(os.environ.get("RECIPE_DIR", Path(__file__).resolve().parents[1]))
TOOLS = Path(__file__).resolve().parents[2] / "tools"


def block(path, marker, end):
    text = path.read_text().split(marker, 1)[1].split(end, 1)[0]
    return "\n".join(line[6:] for line in text.splitlines())


class DrainGitOutput(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.scratch = tempfile.TemporaryDirectory(dir=os.environ["TMPDIR"])
        cls.addClassCleanup(cls.scratch.cleanup)
        cls.root = Path(cls.scratch.name)
        cls.repo = cls.root / "repo"
        cls.repo.mkdir()
        cls.git = shutil.which("git")
        cls.env = {
            "PATH": os.environ["PATH"], "HOME": str(cls.root / "home"),
            "TMPDIR": str(cls.root), "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_TERMINAL_PROMPT": "0",
            "GIT_AUTHOR_NAME": "Test", "GIT_AUTHOR_EMAIL": "test@example.com",
            "GIT_COMMITTER_NAME": "Test", "GIT_COMMITTER_EMAIL": "test@example.com",
            "REPO_PATH": str(cls.repo), "EXISTING_BRANCH": "reuse",
            "WORKTREE_DIR": str(cls.root / "worktrees"),
            "AMPLIHACK_BUNDLE_ROOT": str(cls.root / "bundle"),
        }
        Path(cls.env["HOME"]).mkdir()
        tools = cls.root / "bundle/amplifier-bundle/tools"
        tools.mkdir(parents=True)
        shutil.copy(TOOLS / "workflow_pr_branch.sh", tools)
        cls.run_git("init", "-q", "-b", "main")
        cls.run_git("commit", "-q", "--allow-empty", "-m", "initial")
        cls.target = cls.root / "a-target"
        cls.run_git("worktree", "add", "-q", "-b", "reuse", str(cls.target))
        # Real registered worktrees, sorted after the match, exceed even a 64 KiB pipe.
        for number in range(384):
            path = cls.root / (f"z-{number:04d}-" + "x" * 200)
            cls.run_git("worktree", "add", "-q", "--detach", "--no-checkout", str(path))
        cls.listing = cls.run_git("worktree", "list", "--porcelain").stdout
        assert len(cls.listing.split("branch refs/heads/reuse\n", 1)[1]) > 65536
        # Inject an error after genuine output, including a valid match.
        bin_dir = cls.root / "bin"
        bin_dir.mkdir()
        wrapper = bin_dir / "git"
        wrapper.write_text(
            '#!/usr/bin/env bash\n'
            '"$REAL_GIT" "$@"\nrc=$?\n'
            'if [[ "$*" == "$FAIL_GIT" ]]; then exit 42; fi\nexit "$rc"\n'
        )
        wrapper.chmod(0o755)
        cls.env.update(PATH=str(bin_dir) + os.pathsep + cls.env["PATH"],
                       REAL_GIT=cls.git, FAIL_GIT="")
        cls.steps = {
            "default": block(RECIPES / "workflow-worktree.yaml",
                             "    command: |\n", "    output:"),
            "consensus": block(RECIPES / "consensus-issue-worktree.yaml",
                               "      ```bash\n", "      ```"),
        }

    @classmethod
    def run_git(cls, *args):
        return subprocess.run([cls.git, *args], cwd=cls.repo, env=cls.env,
                              text=True, capture_output=True, check=True)

    def run_body(self, body, **overrides):
        return subprocess.run(["bash", "-euo", "pipefail", "-c", body],
                              cwd=self.repo, env=dict(self.env, **overrides),
                              text=True, capture_output=True)

    def test_existing_branch_reuses_worktree_with_large_output(self):
        for name, body in self.steps.items():
            with self.subTest(recipe=name):
                result = self.run_body(body)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(json.loads(result.stdout)["worktree_path"],
                                 str(self.target))

    def test_git_failure_after_match_stops_step(self):
        for name, body in self.steps.items():
            with self.subTest(recipe=name):
                result = self.run_body(body, FAIL_GIT="worktree list --porcelain")
                self.assertEqual(result.returncode, 42, result.stderr)
                self.assertEqual(result.stdout, "")

    def test_lookup_keeps_first_match_and_handles_no_match(self):
        self.run_git("worktree", "add", "-q", "--force", str(self.root / "b-target"),
                     "reuse")
        for name, body in self.steps.items():
            lookup = re.search(r'EXISTING_WT="\$\(git worktree list.*?\n\s*\'\)"',
                               body, re.S).group()
            for branch, expected in (("reuse", str(self.target)), ("absent", "")):
                with self.subTest(recipe=name, branch=branch):
                    result = self.run_body(lookup + '\nprintf "%s" "$EXISTING_WT"',
                                           BRANCH_NAME=branch)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(result.stdout, expected)

    def test_operations_drains_changed_and_untracked_files(self):
        routing = (RECIPES / "smart-execute-routing.yaml").read_text()
        step = routing.split('  - id: "ops-file-change-check"', 1)[1]
        body = step.split("    command: |\n", 1)[1].split("    output:", 1)[0]
        body = "\n".join(line[6:] for line in body.splitlines())
        # Both lists exceed a pipe buffer. Test each list independently.
        for number in range(900):
            (self.repo / (f"file-{number:04d}-" + "x" * 100)).touch()
        result = self.run_body(body)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), "true")
        self.run_git("add", ".")
        self.run_git("commit", "-q", "-m", "files")
        for path in self.repo.glob("file-*"):
            path.write_text("changed\n")
        result = self.run_body(body)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), "true")
        for command in ("diff --name-only", "ls-files --others --exclude-standard"):
            with self.subTest(failure=command):
                result = self.run_body(body, FAIL_GIT=command)
                self.assertEqual(result.returncode, 42, result.stderr)


if __name__ == "__main__":
    unittest.main()
