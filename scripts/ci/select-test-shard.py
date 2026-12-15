#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0

"""Deterministically partition all Cargo workspace packages across N test shards.

Uses `cargo metadata --no-deps` so newly added crates are automatically included
without editing CI YAML. Packages are weighted by Rust source size plus per-target
link cost and assigned with greedy longest-processing-time-first (LPT) bin
packing so heavy crates land on different shards.

Usage:
    python scripts/ci/select-test-shard.py --shard 1 --total 4
    python scripts/ci/select-test-shard.py --verify --total 4
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path
from typing import Iterable

# Link cost dominates uncacheable `cargo test` time on Windows because sccache
# cannot cache binary/test-harness links. Weight every crate with a base link
# overhead plus extra weight per compiled binary/integration-test target.
BASE_PACKAGE_WEIGHT = 25_000
LINKED_TARGET_WEIGHT = 60_000
BIN_TARGET_WEIGHT = 120_000
SOURCE_DIRS = ("src", "tests", "benches", "examples")


def _rust_source_bytes(manifest_dir: Path) -> int:
    total = 0
    for dirname in SOURCE_DIRS:
        root = manifest_dir / dirname
        if not root.is_dir():
            continue
        for path in root.rglob("*.rs"):
            try:
                total += path.stat().st_size
            except OSError:
                continue
    return total


def package_weight(package: dict) -> int:
    """Estimate compile+link+test weight for one Cargo metadata package dict."""
    manifest_path = Path(package["manifest_path"])
    weight = BASE_PACKAGE_WEIGHT + _rust_source_bytes(manifest_path.parent)
    for target in package.get("targets", ()):
        kinds = set(target.get("kind", ()))
        if "bin" in kinds:
            weight += BIN_TARGET_WEIGHT
        elif "test" in kinds:
            weight += LINKED_TARGET_WEIGHT
    return weight


def partition_packages(
    weighted_packages: Iterable[tuple[str, int]], total_shards: int
) -> list[list[tuple[str, int]]]:
    """Partition `(name, weight)` items into `total_shards` balanced buckets."""
    if total_shards < 1:
        raise ValueError("total_shards must be >= 1")
    ordered = sorted(weighted_packages, key=lambda item: (-item[1], item[0]))
    buckets: list[list[tuple[str, int]]] = [[] for _ in range(total_shards)]
    loads = [0] * total_shards
    for name, weight in ordered:
        idx = min(range(total_shards), key=lambda i: (loads[i], i))
        buckets[idx].append((name, weight))
        loads[idx] += weight
    for bucket in buckets:
        bucket.sort(key=lambda item: item[0])
    return buckets


def workspace_packages(repo_root: Path | None = None) -> list[dict]:
    """Return all Cargo workspace member package dicts from `cargo metadata`."""
    env = os.environ.copy()
    # Metadata reads no compiler output; disable sccache so this works before
    # sccache is installed or started.
    env["RUSTC_WRAPPER"] = ""
    result = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        cwd=repo_root,
        env=env,
        check=True,
        capture_output=True,
        text=True,
    )
    meta = json.loads(result.stdout)
    member_ids = set(meta.get("workspace_members", ()))
    return [pkg for pkg in meta.get("packages", ()) if pkg["id"] in member_ids]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Select one balanced shard of Cargo workspace packages."
    )
    parser.add_argument("--total", type=int, required=True, help="Total number of shards")
    parser.add_argument("--shard", type=int, help="1-based shard index to print")
    parser.add_argument(
        "--verify",
        action="store_true",
        help="Verify complete disjoint coverage and print shard balance table",
    )
    parser.add_argument(
        "--manifest-dir",
        type=Path,
        default=None,
        help="Optional workspace root directory",
    )
    args = parser.parse_args(argv)

    if args.total < 1:
        parser.error("--total must be >= 1")
    if not args.verify and args.shard is None:
        parser.error("either --shard or --verify is required")
    if args.shard is not None and not (1 <= args.shard <= args.total):
        parser.error(f"--shard must be between 1 and {args.total}")

    packages = workspace_packages(args.manifest_dir)
    weighted = [(pkg["name"], package_weight(pkg)) for pkg in packages]
    buckets = partition_packages(weighted, args.total)

    all_names = [name for bucket in buckets for name, _ in bucket]
    expected_names = sorted(pkg["name"] for pkg in packages)
    if sorted(all_names) != expected_names or len(all_names) != len(set(all_names)):
        print("error: shard partition lost or duplicated workspace packages", file=sys.stderr)
        return 1

    if args.verify:
        total_weight = sum(weight for _, weight in weighted)
        print(f"Workspace packages: {len(expected_names)}, total weight: {total_weight:,}")
        for idx, bucket in enumerate(buckets, start=1):
            load = sum(weight for _, weight in bucket)
            pct = (load * 100.0 / total_weight) if total_weight else 0.0
            heaviest = sorted(bucket, key=lambda item: (-item[1], item[0]))[:4]
            top_text = ", ".join(f"{name} ({w // 1000}k)" for name, w in heaviest)
            print(f"  shard {idx}/{args.total}: {len(bucket):3d} pkgs, {pct:5.1f}% ({load:,}) | top: {top_text}")
        return 0

    selected = buckets[args.shard - 1]
    shard_weight = sum(weight for _, weight in selected)
    total_weight = sum(weight for _, weight in weighted)
    pct = (shard_weight * 100.0 / total_weight) if total_weight else 0.0
    print(
        f"shard {args.shard}/{args.total}: {len(selected)}/{len(expected_names)} packages ({pct:.1f}% weight)",
        file=sys.stderr,
    )
    for name, _ in selected:
        print(name)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
