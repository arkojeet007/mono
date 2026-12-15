#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0

"""Configure the sccache backend for GitHub Actions workflows.

Uses Cloudflare R2 (via sccache's S3-compatible backend) whenever all four R2
inputs are provided, and falls back cleanly to GitHub Actions Cache (`ghac`)
otherwise — including on fork pull requests where repository variables are
present but secrets are intentionally withheld by GitHub.

Inputs (environment variables):
    R2_ENDPOINT          e.g. https://<account-id>.r2.cloudflarestorage.com
    R2_BUCKET            e.g. koru-sccache
    R2_ACCESS_KEY_ID     R2 API token Access Key ID (from GitHub secret)
    R2_SECRET_ACCESS_KEY R2 API token Secret Access Key (from GitHub secret)
    R2_KEY_PREFIX        Optional key prefix (default: sccache)
    GITHUB_ENV           Path to GitHub Actions env file (unless --dry-run)
"""

from __future__ import annotations

import argparse
import os
import sys
from pathlib import Path
from typing import Mapping


def resolve_sccache_env(env: Mapping[str, str]) -> tuple[dict[str, str], str, str | None]:
    """Decide sccache environment exports from workflow inputs.

    Returns `(exports, mode_summary, warning_message)`. Never includes secret
    values in `mode_summary` or `warning_message`.
    """
    endpoint = env.get("R2_ENDPOINT", "").strip()
    bucket = env.get("R2_BUCKET", "").strip()
    access_key = env.get("R2_ACCESS_KEY_ID", "").strip()
    secret_key = env.get("R2_SECRET_ACCESS_KEY", "").strip()
    prefix = env.get("R2_KEY_PREFIX", "").strip() or "sccache"

    have_secrets = bool(access_key and secret_key)
    have_any_secret = bool(access_key or secret_key)
    have_config = bool(endpoint and bucket)

    if have_secrets and have_config:
        if not endpoint.startswith("https://"):
            return (
                {"SCCACHE_GHA_ENABLED": "true"},
                "GitHub Actions Cache (ghac fallback)",
                "SCCACHE_R2_ENDPOINT must start with https://; falling back to ghac",
            )
        return (
            {
                "SCCACHE_BUCKET": bucket,
                "SCCACHE_ENDPOINT": endpoint,
                "SCCACHE_REGION": "auto",
                "SCCACHE_S3_USE_SSL": "true",
                "SCCACHE_S3_KEY_PREFIX": prefix,
                "AWS_ACCESS_KEY_ID": access_key,
                "AWS_SECRET_ACCESS_KEY": secret_key,
            },
            f"Cloudflare R2 (bucket={bucket}, prefix={prefix})",
            None,
        )

    warning = None
    if have_any_secret and not (have_secrets and have_config):
        warning = (
            "Incomplete Cloudflare R2 sccache configuration "
            "(need SCCACHE_R2_ENDPOINT, SCCACHE_R2_BUCKET, SCCACHE_R2_ACCESS_KEY_ID, "
            "and SCCACHE_R2_SECRET_ACCESS_KEY); falling back to ghac"
        )
    return (
        {"SCCACHE_GHA_ENABLED": "true"},
        "GitHub Actions Cache (ghac fallback)",
        warning,
    )


def format_github_env(exports: Mapping[str, str]) -> str:
    lines = []
    for key, value in exports.items():
        if "\n" in value or "\r" in value:
            raise ValueError(f"sccache env value for {key} contains newline")
        lines.append(f"{key}={value}\n")
    return "".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Configure sccache for Cloudflare R2 with automatic ghac fallback."
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Print resolved mode without modifying GITHUB_ENV",
    )
    args = parser.parse_args(argv)

    exports, summary, warning = resolve_sccache_env(os.environ)
    if warning:
        print(f"::warning::{warning}", file=sys.stderr)
    print(f"sccache backend: {summary}")

    if args.dry_run:
        return 0

    github_env = os.environ.get("GITHUB_ENV", "").strip()
    if not github_env:
        print("error: GITHUB_ENV is not set (use --dry-run locally)", file=sys.stderr)
        return 1

    with Path(github_env).open("a", encoding="utf-8") as handle:
        handle.write(format_github_env(exports))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
