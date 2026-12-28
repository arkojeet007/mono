# SPDX-License-Identifier: MPL-2.0

"""Exercise cmd -> PowerShell -> npm-style shims without real builds or clients."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


@unittest.skipUnless(os.name == "nt", "Windows launcher")
class RootArguments(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="koru root ")
        self.addCleanup(self.temp.cleanup)
        self.repo = Path(self.temp.name).resolve()
        self.dev = self.repo / "scripts/dev"
        self.dev.mkdir(parents=True)
        shutil.copyfile(ROOT / "koru.bat", self.repo / "koru.bat")
        shutil.copyfile(ROOT / "scripts/dev/mcp-registration.ps1", self.dev / "mcp-registration.ps1")
        script = (ROOT / "scripts/dev/root-stack.ps1").read_text()
        # All production parsing, environment, build and registration run. Stop
        # at the native UI boundary; fixtures never contain a Koru executable.
        script = script.replace(
            "    # Start-Process joins ArgumentList into a Windows command line.",
            '    [Console]::WriteLine("TEST_LAUNCH_ROOT=" + $Root)\n'
            '    exit 0\n'
            "    # Start-Process joins ArgumentList into a Windows command line.",
        )
        script = script.replace(
            '    $agent = Join-Path $bin "koru-agent.exe"',
            '    if ($Action -ne "Start") {\n'
            '        [Console]::WriteLine("TEST_ACTION=" + $Action + ";ROOT=" + $Root)\n'
            '        exit 0\n    }\n'
            '    $agent = Join-Path $bin "koru-agent.exe"',
        )
        (self.dev / "root-stack.ps1").write_text(script)
        (self.dev / "stop-exact-exe.ps1").write_text(
            'param([string[]]$ExecutablePath)\n'
            '[Console]::WriteLine("TEST_STOP=" + ($ExecutablePath -join ";"))\n'
        )
        setup = self.repo / "scripts/setup"
        setup.mkdir()
        for name in ["fetch-fonts", "fetch-third-party", "fetch-voice-runtime"]:
            (setup / (name + ".ps1")).write_text('Write-Host "TEST_SETUP"\n')
        self.stub = self.repo / "stubs"
        self.stub.mkdir()
        self.log = self.repo / "calls.jsonl"
        collector = self.stub / "collect.py"
        collector.write_text(
            'import json, os, sys\n'
            'from pathlib import Path\n'
            'with open(os.environ["TEST_CALLS"], "a") as f:\n'
            '    f.write(json.dumps(sys.argv[1:]) + "\\n")\n'
            'if sys.argv[1] == "git":\n'
            '    print(os.environ.get("TEST_BRANCH", "sliechti/a2ui") '
            'if "branch" in sys.argv else "abc1234")\n'
            'if sys.argv[1] == "claude" and "TEST_CLAUDE_STATE" in os.environ:\n'
            '    state = Path(os.environ["TEST_CLAUDE_STATE"])\n'
            '    mode = os.environ.get("TEST_CLAUDE_FAIL")\n'
            '    if sys.argv[3] == "remove":\n'
            '        if mode == "remove": sys.exit(9)\n'
            '        state.unlink()\n'
            '        sys.exit(0)\n'
            '    if state.exists():\n'
            '        name = os.environ.get("TEST_DUPLICATE_NAME", sys.argv[6])\n'
            '        scope = os.environ.get("TEST_DUPLICATE_SCOPE", "user")\n'
            '        stream = sys.stdout if os.environ.get("TEST_DUPLICATE_STREAM") == "stdout" else sys.stderr\n'
            '        print(f"MCP server {name} already exists in {scope} config", file=stream)\n'
            '        sys.exit(1)\n'
            '    if mode == "readd": sys.exit(8)\n'
            '    state.write_text(json.dumps(sys.argv[2:]))\n'
            'sys.exit(int(os.environ.get("TEST_FAIL_CODE", "7")) '
            'if sys.argv[1] == os.environ.get("TEST_FAIL") else 0)\n'
        )
        for command in ["sccache", "cargo", "cmake", "git", "claude", "codex", "gemini"]:
            (self.stub / (command + ".cmd")).write_text(
                f'@"{sys.executable}" "{collector}" {command} %*\n'
            )
        self.env = os.environ.copy()
        for key in list(self.env):
            if key.startswith(("KORU_", "ROOT_COMMAND_")) or key in ("CARGO_TARGET_DIR", "BOT_CHECKOUT_SANDBOX"):
                del self.env[key]
        system = Path(os.environ["SystemRoot"]) / "System32"
        self.env.update({
            "PATH": os.pathsep.join(map(str, [self.stub, system, system / "WindowsPowerShell/v1.0"])),
            "TEST_CALLS": str(self.log),
        })

    def run_launcher(self, *args):
        # cmd.exe does not interpret backslash as an escape before a quote.
        # Quote every argument ourselves; list2cmdline uses native CRT rules.
        env = self.env.copy()
        env["TEST_LAUNCHER"] = str(self.repo / "koru.bat")
        command = '"%TEST_LAUNCHER%"'
        for index, arg in enumerate(args):
            env[f"TEST_INPUT_{index}"] = arg
            command += f' "%TEST_INPUT_{index}%"'
        return subprocess.run(
            f'"{os.environ["ComSpec"]}" /d /v:off /s /c "{command}"',
            cwd=self.repo, env=env, capture_output=True, text=True, timeout=30,
        )

    def calls(self, name):
        if not self.log.exists():
            return []
        return [call[1:] for line in self.log.read_text().splitlines()
                if (call := json.loads(line))[0] == name]

    def assert_ok(self, result):
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_flag_default_root_and_full_branch_registration(self):
        result = self.run_launcher("root", "--mcp")
        self.assert_ok(result)
        expected = str(self.repo / ".dev-data/root-mode")
        self.assertIn("TEST_LAUNCH_ROOT=" + expected, result.stdout)
        self.assertFalse((self.repo / "--mcp").exists())
        self.assertEqual(self.calls("cargo"), [[
            "build", "--target-dir", str(self.repo / "target"),
            "-p", "koru-agent", "-p", "koru", "-p", "koru-mcp",
            "-p", "koru-voice-worker", "-p", "koru-read-worker",
            "--features", "koru-read-worker/recognition",
        ]])
        self.assertIn(str(self.repo / "target/debug/koru-voice-worker.exe"), result.stdout)
        for cli in ["claude", "codex", "gemini"]:
            call = self.calls(cli)[0]
            self.assertIn("koru_sliechti_a2ui", call)
            self.assertEqual(call[-2:], ["--root", expected])
            self.assertIn(str(self.repo / "target/debug/koru-mcp.exe"), call)

    def test_cloud_root_builds_matching_preview_with_isolated_tickets(self):
        companion = self.repo / ".dev-data/cloud-bot-preview"
        companion.mkdir(parents=True)
        (companion / "novnc").mkdir()
        for name in ("koru-cloud-prepare.ps1", "koru-cloud-setup.ps1", "cloud_peer.exe",
                     "computer.py", "route.py", "viewer.py"):
            (companion / name).touch()
        for name in ("agent37.host", "agent37.pool", "agent37.shared", "agent37.light"):
            (companion / name).write_text("a" * 64)
        build = self.repo / "target/debug"
        build.mkdir(parents=True)
        for name in ("koru", "koru-agent", "koru-mcp", "koru-read-worker",
                     "koru-voice-worker", "koru-bot-session"):
            (build / (name + ".exe")).touch()
        (build / "vm-existing.json").touch()
        result = self.run_launcher("root", ".dev-data\\root-cloud")
        self.assert_ok(result)
        self.assertIn("Move to cloud uses an existing account Pod", result.stdout)
        self.assertIn("Test Pod checkout simulates deployment with Stripe test mode", result.stdout)
        self.assertNotIn("placement preview (real VM)", result.stdout)
        features = self.calls("cargo")[0][-1].split(",")
        self.assertIn("koru/cloud-bot-preview", features)
        self.assertIn("koru-agent/cloud-bot-preview", features)
        out = self.repo / "target/cloud-preview"
        for name in ("koru.exe", "koru-agent.exe", "koru-bot-session.exe", "koru-voice-worker.exe",
                     "koru-cloud-prepare.ps1", "preview-agent.sha256", "agent37.pool"):
            self.assertTrue((out / name).is_file(), name)
        self.assertFalse((out / "vm-existing.json").exists())
        self.assertFalse((self.repo / "target/offline-preview").exists())

        # An assigned Bot pins the companion and its ticket, but the account
        # helper speaks the newly built Agent's protocol on every launch.
        (out / "vm-assigned.json").write_text("keep ticket")
        (out / "cloud_peer.exe").write_bytes(b"keep peer")
        (out / "agent37.pool").write_text("b" * 64)
        helper = out / "koru-bot-session.exe"
        # A live Bot keeps its executable mapped for the entire connection.
        # sort waits on stdin and lets us prove the old process survives.
        shutil.copyfile(Path(os.environ["SystemRoot"]) / "System32/sort.exe", helper)
        (build / "koru-bot-session.exe").write_bytes(b"new")
        self.log.unlink()
        with subprocess.Popen([str(helper)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              creationflags=subprocess.CREATE_NO_WINDOW) as live:
            try:
                self.assert_ok(self.run_launcher("root", ".dev-data\\root-cloud"))
                self.assertEqual(helper.read_bytes(), b"new")
                self.assertIsNone(live.poll())
            finally:
                output, _ = live.communicate(b"live\r\n", timeout=5)
        self.assertEqual(output.strip(), b"live")
        self.assert_ok(self.run_launcher("root", ".dev-data\\root-cloud"))
        self.assertEqual(list(out.glob("koru-bot-session.exe.*")), [])
        self.assertIn("koru-bot-session", self.calls("cargo")[-1])
        self.assertEqual((out / "koru-bot-session.exe").read_bytes(), b"new")
        self.assertEqual((out / "vm-assigned.json").read_text(), "keep ticket")
        self.assertEqual((out / "cloud_peer.exe").read_bytes(), b"keep peer")
        self.assertEqual((out / "agent37.pool").read_text(), "b" * 64)

    def test_spaces_metacharacters_and_trailing_slash_in_either_order(self):
        path = str(self.repo / "data !&%TEST_BRANCH%^ space") + "\\"
        self.env["CARGO_TARGET_DIR"] = "custom target"
        for args in [(path, "--mcp"), ("--mcp", path)]:
            with self.subTest(args=args):
                self.log.unlink(missing_ok=True)
                result = self.run_launcher("root", *args)
                self.assert_ok(result)
                self.assertIn("TEST_LAUNCH_ROOT=" + path, result.stdout)
                for cli in ["claude", "codex", "gemini"]:
                    self.assertEqual(self.calls(cli)[0][-2:], ["--root", path])
                    self.assertIn(str(self.repo / "custom target/debug/koru-mcp.exe"), self.calls(cli)[0])

    def test_plain_root_builds_bridge_without_registration(self):
        self.assert_ok(self.run_launcher("root", ".\\--mcp"))
        self.assertIn("koru-mcp", self.calls("cargo")[0])
        self.assertEqual(self.calls("claude"), [])

    def test_unknown_duplicate_extra_and_empty_arguments_have_no_effects(self):
        for args in [
            ("root", "--invalid"), ("root", "--mcp", "--invalid"),
            ("root", "", "--invalid"), ("root", "--mcp", "one", "two"),
            ("root", "one", "two", "--mcp"),
            ("root", "--mcp", "--mcp"), ("root-stop", "--mcp"),
            ("mcp-add", "unsafe&name"), ("mcp-add", "one", "two"),
        ]:
            with self.subTest(args=args):
                self.log.unlink(missing_ok=True)
                result = self.run_launcher(*args)
                self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                self.assertNotIn("TEST_SETUP", result.stdout)
                self.assertNotIn("TEST_STOP", result.stdout)
                self.assertFalse(self.log.exists())

    def test_open_and_stop_keep_the_supplied_path(self):
        path = str(self.repo / "another root") + "\\"
        for verb, action in [("root-open", "Open"), ("root-stop", "Stop")]:
            result = self.run_launcher(verb, path)
            self.assert_ok(result)
            self.assertIn(f"TEST_ACTION={action};ROOT={path}", result.stdout)

    def test_multiple_roots_build_first_and_open_or_stop_each_path(self):
        first = str(self.repo / "root one") + "\\"
        second = str(self.repo / "root two") + "\\"
        result = self.run_launcher("root", first, second)
        self.assert_ok(result)
        self.assertIn("TEST_LAUNCH_ROOT=" + first, result.stdout)
        self.assertIn("TEST_ACTION=Open;ROOT=" + second, result.stdout)
        self.assertEqual(len(self.calls("cargo")), 1)
        for verb, action in [("root-open", "Open"), ("root-stop", "Stop")]:
            with self.subTest(verb=verb):
                result = self.run_launcher(verb, first, second)
                self.assert_ok(result)
                self.assertIn(f"TEST_ACTION={action};ROOT={first}", result.stdout)
                self.assertIn(f"TEST_ACTION={action};ROOT={second}", result.stdout)

    def test_client_failure_is_named_and_prevents_launch(self):
        self.env["TEST_FAIL"] = "claude"
        result = self.run_launcher("root", "--mcp")
        self.assertNotEqual(result.returncode, 0)
        error = " ".join(result.stderr.split())
        self.assertIn("claude (exit 7)", error)
        self.assertNotIn("TEST_LAUNCH_ROOT", result.stdout)
        self.assertEqual(len(self.calls("gemini")), 1)
        self.assertEqual(len(self.calls("claude")), 1)

    def claude_state(self, existing=False):
        state = self.repo / "claude-test-state.json"
        self.env["TEST_CLAUDE_STATE"] = str(state)
        if existing:
            state.write_text('["existing registration"]')
        return state

    def test_repeat_claude_registration_refreshes_current_root(self):
        state = self.claude_state()
        self.assert_ok(self.run_launcher("root", "--mcp"))
        path = str(self.repo / "updated !&%TEST_BRANCH%^ root") + "\\"
        self.assert_ok(self.run_launcher("root", path, "--mcp"))
        calls = self.calls("claude")
        self.assertEqual([call[1] for call in calls], ["add", "add", "remove", "add"])
        self.assertEqual(calls[2], ["mcp", "remove", "--scope", "user", "koru_sliechti_a2ui"])
        self.assertEqual(calls[1], calls[3])
        self.assertEqual(json.loads(state.read_text())[-2:], ["--root", path])
        self.assertEqual(len(self.calls("codex")), 2)
        self.assertEqual(len(self.calls("gemini")), 2)

    def test_claude_duplicate_stdout_replaces_only_the_named_user_entry(self):
        self.claude_state(existing=True)
        self.env["TEST_DUPLICATE_STREAM"] = "stdout"
        self.assert_ok(self.run_launcher("root", "--mcp"))
        calls = self.calls("claude")
        self.assertEqual([call[1] for call in calls], ["add", "remove", "add"])
        self.assertEqual(calls[0], calls[2])
        self.assertEqual(calls[1], ["mcp", "remove", "--scope", "user", "koru_sliechti_a2ui"])

    def test_claude_other_name_or_scope_never_triggers_removal(self):
        state = self.claude_state(existing=True)
        for name, scope in [("another_server", "user"), ("koru_sliechti_a2ui", "project")]:
            with self.subTest(name=name, scope=scope):
                self.log.unlink(missing_ok=True)
                self.env["TEST_DUPLICATE_NAME"] = name
                self.env["TEST_DUPLICATE_SCOPE"] = scope
                result = self.run_launcher("root", "--mcp")
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual([call[1] for call in self.calls("claude")], ["add"])
                self.assertEqual(state.read_text(), '["existing registration"]')
                self.assertNotIn("TEST_LAUNCH_ROOT", result.stdout)

    def test_claude_removal_failure_does_not_attempt_replacement(self):
        state = self.claude_state(existing=True)
        self.env["TEST_CLAUDE_FAIL"] = "remove"
        result = self.run_launcher("root", "--mcp")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual([call[1] for call in self.calls("claude")], ["add", "remove"])
        self.assertTrue(state.exists())
        self.assertIn("removal failed (exit 9)", " ".join(result.stderr.split()))
        self.assertIn("replacement was not attempted", " ".join(result.stderr.split()))
        self.assertEqual(len(self.calls("gemini")), 1)
        self.assertNotIn("TEST_LAUNCH_ROOT", result.stdout)

    def test_claude_replacement_failure_reports_possibly_missing_entry(self):
        state = self.claude_state(existing=True)
        self.env["TEST_CLAUDE_FAIL"] = "readd"
        result = self.run_launcher("root", "--mcp")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual([call[1] for call in self.calls("claude")], ["add", "remove", "add"])
        self.assertFalse(state.exists())
        self.assertIn("replacement failed (exit 8)", " ".join(result.stderr.split()))
        self.assertIn("entry may now be missing; retry this command", " ".join(result.stderr.split()))
        self.assertEqual(len(self.calls("gemini")), 1)
        self.assertNotIn("TEST_LAUNCH_ROOT", result.stdout)

    def test_build_failure_does_not_register(self):
        self.env["TEST_FAIL"] = "cargo"
        result = self.run_launcher("root", "--mcp")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.calls("claude"), [])
        self.assertNotIn("TEST_LAUNCH_ROOT", result.stdout)

    def test_mcp_add_keeps_default_name_and_explicit_root(self):
        self.env["KORU_ROOT"] = str(self.repo / "chosen !&%TEST_BRANCH%^ root") + "\\"
        result = self.run_launcher("mcp-add")
        self.assert_ok(result)
        self.assertEqual(self.calls("codex")[0][2], "koru")
        self.assertEqual(self.calls("codex")[0][-2:], ["--root", self.env["KORU_ROOT"]])
        self.assertEqual(self.calls("cargo")[0][-2:], ["-p", "koru-mcp"])

    def test_root_inherits_exact_environment_root(self):
        path = str(self.repo / "inherited !&%TEST_BRANCH%^ root") + "\\"
        self.env["KORU_ROOT"] = path
        result = self.run_launcher("root", "--mcp")
        self.assert_ok(result)
        self.assertIn("TEST_LAUNCH_ROOT=" + path, result.stdout)
        for cli in ["claude", "codex", "gemini"]:
            self.assertEqual(self.calls(cli)[0][-2:], ["--root", path])

    def test_missing_clients_fail_without_launching(self):
        for cli in ["claude", "codex", "gemini"]:
            (self.stub / (cli + ".cmd")).unlink()
        result = self.run_launcher("root", "--mcp")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("nothing was registered", " ".join(result.stderr.split()))
        self.assertNotIn("TEST_LAUNCH_ROOT", result.stdout)

    def test_detached_head_has_checkout_and_commit_name(self):
        self.env["TEST_BRANCH"] = ""
        self.assert_ok(self.run_launcher("root", "--mcp"))
        name = self.calls("codex")[0][2]
        self.assertTrue(name.startswith("koru_koru_root_"), name)
        self.assertTrue(name.endswith("_abc1234"), name)


if __name__ == "__main__":
    unittest.main()
