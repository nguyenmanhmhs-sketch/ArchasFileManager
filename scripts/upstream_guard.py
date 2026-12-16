#!/usr/bin/env python3
"""Upstream update filter and fork invariant guard for ArchasFileManager.

Commands:
  check [--fetch] [--upstream REF] [--report PATH]
  simulate-merge [--upstream REF]
  plan-cherry-pick [--upstream REF]
  verify-fork
"""

from __future__ import annotations

import argparse
import dataclasses
import pathlib
import re
import subprocess
import sys
import tomllib
from typing import Iterable


DEFAULT_CONFIG = ".fork/protected.toml"


@dataclasses.dataclass(frozen=True)
class CommitReport:
    sha: str
    short_sha: str
    subject: str
    status: str  # "SAFE" | "REVIEW" | "BLOCKED"
    reasons: tuple[str, ...]
    files: tuple[str, ...]


def run_git(repo_root: pathlib.Path, args: list[str], check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", *args],
        cwd=repo_root,
        text=True,
        capture_output=True,
        check=check,
    )


def load_config(repo_root: pathlib.Path, config_path: str = DEFAULT_CONFIG) -> dict:
    full_path = repo_root / config_path
    with full_path.open("rb") as f:
        return tomllib.load(f)


def is_ignored_fork_path(path: str, ignore_prefixes: Iterable[str]) -> bool:
    return any(path == p.rstrip("/") or path.startswith(p) for p in ignore_prefixes)


def get_merge_base(repo_root: pathlib.Path, upstream_ref: str) -> str:
    res = run_git(repo_root, ["merge-base", "HEAD", upstream_ref])
    return res.stdout.strip()


def get_fork_modified_files(
    repo_root: pathlib.Path,
    merge_base: str,
    ignore_prefixes: Iterable[str],
) -> set[str]:
    res = run_git(repo_root, ["diff", "--name-only", f"{merge_base}..HEAD"])
    files = set()
    for line in res.stdout.splitlines():
        path = line.strip()
        if path and not is_ignored_fork_path(path, ignore_prefixes):
            files.add(path)
    return files


def get_upstream_commits(repo_root: pathlib.Path, merge_base: str, upstream_ref: str) -> list[tuple[str, str, str]]:
    res = run_git(
        repo_root,
        ["log", "--reverse", "--no-merges", "--format=%H%x09%h%x09%s", f"{merge_base}..{upstream_ref}"],
    )
    commits: list[tuple[str, str, str]] = []
    for line in res.stdout.splitlines():
        parts = line.split("\t", 2)
        if len(parts) == 3:
            commits.append((parts[0], parts[1], parts[2]))
    return commits


def get_commit_files(repo_root: pathlib.Path, sha: str) -> list[str]:
    res = run_git(repo_root, ["show", "--name-only", "--format=", sha])
    return [line.strip() for line in res.stdout.splitlines() if line.strip()]


def get_commit_diff_added_removed(repo_root: pathlib.Path, sha: str) -> str:
    res = run_git(repo_root, ["show", "--format=", "--unified=0", sha])
    lines = []
    for line in res.stdout.splitlines():
        if (line.startswith("+") and not line.startswith("+++")) or (
            line.startswith("-") and not line.startswith("---")
        ):
            lines.append(line[1:])
    return "\n".join(lines)


def merge_tree_conflicts(
    repo_root: pathlib.Path,
    target_ref: str,
    merge_base_override: str | None = None,
) -> list[str]:
    """Run in-memory merge-tree without touching the working tree.

    Returns a list of conflicting file paths, or an empty list if clean.
    """
    cmd = ["merge-tree", "--write-tree"]
    if merge_base_override:
        cmd.append(f"--merge-base={merge_base_override}")
    cmd.extend(["HEAD", target_ref])
    res = run_git(repo_root, cmd, check=False)
    if res.returncode == 0:
        return []
    conflicts: list[str] = []
    for line in res.stdout.splitlines():
        m = re.search(r"CONFLICT \([^)]+\): Merge conflict in (.+)$", line)
        if m:
            conflicts.append(m.group(1).strip())
        elif line.startswith("CONFLICT "):
            conflicts.append(line.strip())
    if not conflicts:
        # Fallback if git returned non-zero for another conflict format
        conflicts.append(res.stderr.strip() or "merge-tree reported conflict")
    return conflicts


def classify_commit(
    repo_root: pathlib.Path,
    sha: str,
    short_sha: str,
    subject: str,
    fork_files: set[str],
    always_blocked_paths: set[str],
    adjacent_dirs: list[str],
    watched_symbols: list[str],
) -> CommitReport:
    files = get_commit_files(repo_root, sha)
    reasons: list[str] = []
    status = "SAFE"

    blocked_hits = sorted(f for f in files if f in always_blocked_paths)
    if blocked_hits:
        status = "BLOCKED"
        reasons.append(f"touches protected fork config: {', '.join(blocked_hits)}")

    fork_hits = sorted(f for f in files if f in fork_files)
    if fork_hits:
        status = "BLOCKED"
        reasons.append(f"modifies fork-changed file(s): {', '.join(fork_hits)}")

    # Check per-commit cherry-pick conflict (using sha^ as merge-base) so one earlier
    # conflicting commit on upstream doesn't mask unrelated later commits.
    conflicts = merge_tree_conflicts(repo_root, sha, merge_base_override=f"{sha}^")
    if conflicts:
        status = "BLOCKED"
        reasons.append(f"cherry-pick conflict: {', '.join(conflicts[:5])}")

    if status != "BLOCKED":
        adj_hits = sorted(f for f in files if any(f.startswith(d) for d in adjacent_dirs))
        if adj_hits:
            status = "REVIEW"
            reasons.append(f"adjacent module: {', '.join(adj_hits[:5])}")

        if watched_symbols:
            changed_text = get_commit_diff_added_removed(repo_root, sha)
            sym_hits = [s for s in watched_symbols if re.search(rf"\b{re.escape(s)}\b", changed_text)]
            if sym_hits:
                status = "REVIEW"
                reasons.append(f"references watched symbol(s): {', '.join(sym_hits)}")

    if not reasons:
        reasons.append("disjoint from fork changes")

    return CommitReport(
        sha=sha,
        short_sha=short_sha,
        subject=subject,
        status=status,
        reasons=tuple(reasons),
        files=tuple(files),
    )


def analyze_upstream(repo_root: pathlib.Path, cfg: dict, upstream_ref: str) -> tuple[str, set[str], list[CommitReport]]:
    protection = cfg.get("protection", {})
    ignore_prefixes = protection.get("ignore_fork_paths", [])
    always_blocked = set(protection.get("always_blocked_paths", []))
    adjacent_dirs = list(protection.get("adjacent_dirs", []))
    watched_symbols = list(protection.get("watched_symbols", []))

    merge_base = get_merge_base(repo_root, upstream_ref)
    fork_files = get_fork_modified_files(repo_root, merge_base, ignore_prefixes)
    commits = get_upstream_commits(repo_root, merge_base, upstream_ref)
    reports = [
        classify_commit(
            repo_root,
            sha,
            short_sha,
            subject,
            fork_files,
            always_blocked,
            adjacent_dirs,
            watched_symbols,
        )
        for sha, short_sha, subject in commits
    ]
    return merge_base, fork_files, reports


def format_markdown_report(upstream_ref: str, merge_base: str, fork_files: set[str], reports: list[CommitReport]) -> str:
    counts = {
        "SAFE": sum(1 for r in reports if r.status == "SAFE"),
        "REVIEW": sum(1 for r in reports if r.status == "REVIEW"),
        "BLOCKED": sum(1 for r in reports if r.status == "BLOCKED"),
    }
    lines = [
        "# Upstream Guard Report",
        "",
        f"- Upstream ref: `{upstream_ref}`",
        f"- Merge base: `{merge_base[:8]}`",
        f"- Fork-modified files protected: **{len(fork_files)}**",
        f"- Commits analyzed: **{len(reports)}** "
        f"(SAFE: {counts['SAFE']}, REVIEW: {counts['REVIEW']}, BLOCKED: {counts['BLOCKED']})",
        "",
        "| Status | Commit | Summary | Reason |",
        "| --- | --- | --- | --- |",
    ]
    badge = {"SAFE": "🟢 SAFE", "REVIEW": "🟡 REVIEW", "BLOCKED": "🔴 BLOCKED"}
    for r in reports:
        subj = r.subject.replace("|", "\\|")
        rsn = "; ".join(r.reasons).replace("|", "\\|")
        lines.append(f"| {badge[r.status]} | `{r.short_sha}` | {subj} | {rsn} |")
    lines.append("")
    return "\n".join(lines)


def verify_fork(repo_root: pathlib.Path, cfg: dict) -> list[str]:
    fork_cfg = cfg.get("fork", {})
    errors: list[str] = []

    expected_repo = fork_cfg.get("expected_release_repo")
    require_empty = fork_cfg.get("require_empty_release_repo", False)
    if expected_repo is not None or require_empty:
        release_toml = repo_root / "release.toml"
        if not release_toml.is_file():
            errors.append("Missing release.toml")
        else:
            with release_toml.open("rb") as f:
                data = tomllib.load(f)
            repo_val = str(data.get("repo", "")).strip()
            if expected_repo is not None:
                if repo_val != str(expected_repo).strip():
                    errors.append(
                        f'release.toml must have repo = "{expected_repo}" (found repo = "{repo_val}")'
                    )
            elif repo_val:
                errors.append(f'release.toml must have repo = "" (found repo = "{repo_val}")')

    for rel_path in fork_cfg.get("required_files", []):
        if not (repo_root / rel_path).is_file():
            errors.append(f"Required fork file missing: {rel_path}")

    forbidden = list(fork_cfg.get("forbidden_patterns", []))
    scan_paths = list(fork_cfg.get("forbidden_scan_paths", []))
    for rel_path in scan_paths:
        p = repo_root / rel_path
        if not p.is_file():
            continue
        text = p.read_text(encoding="utf-8", errors="ignore")
        for pat in forbidden:
            if pat in text:
                errors.append(f"Forbidden upstream link '{pat}' found in {rel_path}")

    return errors


def cmd_check(args: argparse.Namespace, repo_root: pathlib.Path, cfg: dict) -> int:
    upstream_ref = args.upstream or cfg.get("upstream", {}).get("remote_ref", "upstream/main")
    if args.fetch:
        remote = upstream_ref.split("/", 1)[0]
        run_git(repo_root, ["fetch", remote])
    merge_base, fork_files, reports = analyze_upstream(repo_root, cfg, upstream_ref)
    md = format_markdown_report(upstream_ref, merge_base, fork_files, reports)
    if args.report:
        out = pathlib.Path(args.report)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(md, encoding="utf-8")
        print(f"Report written to {out}")
    counts = {k: sum(1 for r in reports if r.status == k) for k in ("SAFE", "REVIEW", "BLOCKED")}
    print(
        f"Upstream {upstream_ref} (base {merge_base[:8]}), "
        f"{len(fork_files)} protected fork files, {len(reports)} new commit(s): "
        f"SAFE={counts['SAFE']} REVIEW={counts['REVIEW']} BLOCKED={counts['BLOCKED']}"
    )
    for r in reports:
        print(f"  [{r.status:7}] {r.short_sha} {r.subject} -- {'; '.join(r.reasons)}")
    return 0


def cmd_simulate_merge(args: argparse.Namespace, repo_root: pathlib.Path, cfg: dict) -> int:
    upstream_ref = args.upstream or cfg.get("upstream", {}).get("remote_ref", "upstream/main")
    conflicts = merge_tree_conflicts(repo_root, upstream_ref)
    if not conflicts:
        print(f"Clean merge-tree simulation between HEAD and {upstream_ref}.")
        return 0
    print(f"Simulated merge conflicts between HEAD and {upstream_ref} ({len(conflicts)}):")
    for c in conflicts:
        print(f"  - {c}")
    return 1


def cmd_plan_cherry_pick(args: argparse.Namespace, repo_root: pathlib.Path, cfg: dict) -> int:
    upstream_ref = args.upstream or cfg.get("upstream", {}).get("remote_ref", "upstream/main")
    _, _, reports = analyze_upstream(repo_root, cfg, upstream_ref)
    safe = [r for r in reports if r.status == "SAFE"]
    if not safe:
        print(f"No SAFE commits found in {upstream_ref}.")
        return 0
    print(f"# SAFE commits to cherry-pick from {upstream_ref} ({len(safe)}):")
    for r in safe:
        print(f"git cherry-pick {r.short_sha}  # {r.subject}")
    return 0


def cmd_verify_fork(_args: argparse.Namespace, repo_root: pathlib.Path, cfg: dict) -> int:
    errors = verify_fork(repo_root, cfg)
    if errors:
        print("Fork verification FAILED:", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1
    print("Fork verification PASSED.")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="ArchasFileManager upstream update filter and fork guard")
    parser.add_argument("--config", default=DEFAULT_CONFIG, help="Path to protected.toml")
    sub = parser.add_subparsers(dest="command", required=True)

    p_check = sub.add_parser("check", help="Classify commits on upstream ref")
    p_check.add_argument("--fetch", action="store_true", help="Fetch upstream remote before checking")
    p_check.add_argument("--upstream", help="Override upstream ref")
    p_check.add_argument("--report", help="Write Markdown report to file")

    p_sim = sub.add_parser("simulate-merge", help="Run in-memory merge-tree simulation")
    p_sim.add_argument("--upstream", help="Override upstream ref")

    p_cp = sub.add_parser("plan-cherry-pick", help="Print cherry-pick commands for SAFE commits")
    p_cp.add_argument("--upstream", help="Override upstream ref")

    sub.add_parser("verify-fork", help="Verify fork invariants before packaging")

    args = parser.parse_args(argv)
    repo_root = pathlib.Path(run_git(pathlib.Path.cwd(), ["rev-parse", "--show-toplevel"]).stdout.strip())
    cfg = load_config(repo_root, args.config)

    handlers = {
        "check": cmd_check,
        "simulate-merge": cmd_simulate_merge,
        "plan-cherry-pick": cmd_plan_cherry_pick,
        "verify-fork": cmd_verify_fork,
    }
    return handlers[args.command](args, repo_root, cfg)


if __name__ == "__main__":
    raise SystemExit(main())
