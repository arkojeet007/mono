#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0

"""Regression tests for scripts/ci/ helpers (sharding and sccache R2 fallback)."""

from __future__ import annotations

import importlib.util
import io
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
CI_DIR = REPO_ROOT / "scripts" / "ci"


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


sharding = _load_module("select_test_shard", CI_DIR / "select-test-shard.py")
sccache_cfg = _load_module("configure_sccache", CI_DIR / "configure-sccache.py")


class TestSelectTestShard(unittest.TestCase):
    def test_partition_is_disjoint_complete_and_balanced(self) -> None:
        weighted = [
            ("koru", 16_000_000),
            ("koru-agent", 4_000_000),
            ("koru-workspace-host", 3_800_000),
            ("koru-ai-ui", 3_500_000),
            ("koru-editor", 2_800_000),
            ("koru-bots-engine", 2_000_000),
        ] + [(f"crate-{i:02d}", 200_000 + i * 10_000) for i in range(40)]

        buckets = sharding.partition_packages(weighted, total_shards=4)
        self.assertEqual(len(buckets), 4)

        all_names = [name for bucket in buckets for name, _ in bucket]
        self.assertEqual(len(all_names), len(weighted))
        self.assertEqual(sorted(all_names), sorted(name for name, _ in weighted))

        # The four heaviest crates must land in four distinct shards.
        heaviest = {"koru", "koru-agent", "koru-workspace-host", "koru-ai-ui"}
        shards_with_heavy = {
            idx for idx, bucket in enumerate(buckets) if any(n in heaviest for n, _ in bucket)
        }
        self.assertEqual(len(shards_with_heavy), 4)

        # Every bucket should be sorted alphabetically for clean CI logs.
        for bucket in buckets:
            names = [name for name, _ in bucket]
            self.assertEqual(names, sorted(names))

    def test_partition_is_deterministic_across_input_orders(self) -> None:
        items = [("a", 500), ("b", 500), ("c", 500), ("d", 100), ("e", 900)]
        first = sharding.partition_packages(items, total_shards=3)
        second = sharding.partition_packages(list(reversed(items)), total_shards=3)
        self.assertEqual(first, second)

    def test_invalid_total_raises(self) -> None:
        with self.assertRaises(ValueError):
            sharding.partition_packages([("a", 1)], total_shards=0)

    def test_cli_verify_on_temp_workspace(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Cargo.toml").write_text(
                '[workspace]\nresolver = "2"\nmembers = ["crates/*"]\n',
                encoding="utf-8",
            )
            for name, body in (
                ("alpha", "pub fn a() -> i32 { 1 }\n"),
                ("beta", "pub fn b() -> i32 { 2 }\n" * 50),
                ("gamma", "pub fn c() -> i32 { 3 }\n" * 10),
            ):
                crate = root / "crates" / name
                (crate / "src").mkdir(parents=True)
                (crate / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n',
                    encoding="utf-8",
                )
                (crate / "src" / "lib.rs").write_text(body, encoding="utf-8")

            res = subprocess.run(
                [
                    sys.executable,
                    str(CI_DIR / "select-test-shard.py"),
                    "--verify",
                    "--total",
                    "2",
                    "--manifest-dir",
                    str(root),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(res.returncode, 0, msg=res.stderr)
            self.assertIn("Workspace packages: 3,", res.stdout)
            self.assertIn("shard 1/2:", res.stdout)
            self.assertIn("shard 2/2:", res.stdout)

    def test_live_workspace_verify_when_third_party_fetched(self) -> None:
        if not (REPO_ROOT / "third-party" / "crates").is_dir():
            self.skipTest("third-party/crates is not fetched in this job")
        env = os.environ.copy()
        env["RUSTC_WRAPPER"] = ""
        res = subprocess.run(
            [
                sys.executable,
                str(CI_DIR / "select-test-shard.py"),
                "--verify",
                "--total",
                "4",
                "--manifest-dir",
                str(REPO_ROOT),
            ],
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(res.returncode, 0, msg=res.stderr)
        self.assertIn("shard 1/4:", res.stdout)
        self.assertIn("shard 4/4:", res.stdout)


class TestConfigureSccache(unittest.TestCase):
    def test_uses_r2_when_all_four_inputs_present(self) -> None:
        exports, summary, warning = sccache_cfg.resolve_sccache_env(
            {
                "R2_ENDPOINT": "https://abc123.r2.cloudflarestorage.com",
                "R2_BUCKET": "koru-sccache",
                "R2_ACCESS_KEY_ID": "test-access-key",
                "R2_SECRET_ACCESS_KEY": "super-secret-value",
                "R2_KEY_PREFIX": "mono-ci",
            }
        )
        self.assertIsNone(warning)
        self.assertNotIn("SCCACHE_GHA_ENABLED", exports)
        self.assertEqual(exports["SCCACHE_BUCKET"], "koru-sccache")
        self.assertEqual(exports["SCCACHE_ENDPOINT"], "https://abc123.r2.cloudflarestorage.com")
        self.assertEqual(exports["SCCACHE_REGION"], "auto")
        self.assertEqual(exports["SCCACHE_S3_USE_SSL"], "true")
        self.assertEqual(exports["SCCACHE_S3_KEY_PREFIX"], "mono-ci")
        self.assertEqual(exports["AWS_ACCESS_KEY_ID"], "test-access-key")
        self.assertEqual(exports["AWS_SECRET_ACCESS_KEY"], "super-secret-value")
        self.assertIn("Cloudflare R2", summary)
        self.assertNotIn("super-secret-value", summary)
        self.assertNotIn("test-access-key", summary)

    def test_fork_pr_with_vars_but_no_secrets_falls_back_silently_to_ghac(self) -> None:
        exports, summary, warning = sccache_cfg.resolve_sccache_env(
            {
                "R2_ENDPOINT": "https://abc123.r2.cloudflarestorage.com",
                "R2_BUCKET": "koru-sccache",
                "R2_ACCESS_KEY_ID": "",
                "R2_SECRET_ACCESS_KEY": "",
            }
        )
        self.assertIsNone(warning)
        self.assertEqual(exports, {"SCCACHE_GHA_ENABLED": "true"})
        self.assertIn("ghac", summary)

    def test_no_r2_inputs_falls_back_to_ghac(self) -> None:
        exports, _summary, warning = sccache_cfg.resolve_sccache_env({})
        self.assertIsNone(warning)
        self.assertEqual(exports, {"SCCACHE_GHA_ENABLED": "true"})

    def test_partial_secret_warns_and_falls_back_to_ghac(self) -> None:
        exports, _summary, warning = sccache_cfg.resolve_sccache_env(
            {
                "R2_ACCESS_KEY_ID": "only-key",
                "R2_SECRET_ACCESS_KEY": "only-secret",
            }
        )
        self.assertIsNotNone(warning)
        self.assertEqual(exports, {"SCCACHE_GHA_ENABLED": "true"})

    def test_non_https_endpoint_warns_and_falls_back(self) -> None:
        exports, _summary, warning = sccache_cfg.resolve_sccache_env(
            {
                "R2_ENDPOINT": "http://insecure.example.com",
                "R2_BUCKET": "koru-sccache",
                "R2_ACCESS_KEY_ID": "k",
                "R2_SECRET_ACCESS_KEY": "s",
            }
        )
        self.assertIsNotNone(warning)
        self.assertEqual(exports, {"SCCACHE_GHA_ENABLED": "true"})

    def test_main_writes_github_env_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            env_file = Path(tmp) / "github.env"
            old_env = os.environ.copy()
            try:
                for key in (
                    "R2_ENDPOINT",
                    "R2_BUCKET",
                    "R2_ACCESS_KEY_ID",
                    "R2_SECRET_ACCESS_KEY",
                    "R2_KEY_PREFIX",
                ):
                    os.environ.pop(key, None)
                os.environ["GITHUB_ENV"] = str(env_file)
                out = io.StringIO()
                err = io.StringIO()
                with redirect_stdout(out), redirect_stderr(err):
                    rc = sccache_cfg.main([])
                self.assertEqual(rc, 0)
                self.assertEqual(env_file.read_text(encoding="utf-8"), "SCCACHE_GHA_ENABLED=true\n")
                self.assertIn("ghac", out.getvalue())
                self.assertEqual(err.getvalue(), "")
            finally:
                os.environ.clear()
                os.environ.update(old_env)


if __name__ == "__main__":
    unittest.main()
