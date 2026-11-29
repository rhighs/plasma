#!/usr/bin/env python3
"""Opaque-box 4-tier E2E test runner for Plasma TUI (Python 3.11+ stdlib only)."""

from __future__ import annotations

import argparse
import concurrent.futures
import os
import re
import shutil
import signal
import sys
import tempfile
import threading
import time
import traceback
from dataclasses import dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parents[1]
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from e2e.harness import TestCase, TestContext, TestFailure, cleanup_all_active_sessions
from e2e.test_tier1_features import TESTS as TIER1_TESTS
from e2e.test_tier2_boundaries import TESTS as TIER2_TESTS
from e2e.test_tier3_combinations import TESTS as TIER3_TESTS
from e2e.test_tier4_scenarios import TESTS as TIER4_TESTS

ALL_TESTS: list[TestCase] = TIER1_TESTS + TIER2_TESTS + TIER3_TESTS + TIER4_TESTS


@dataclass
class TestResult:
    case: TestCase
    passed: bool
    duration_s: float
    error: str = ""
    kept_dir: Path | None = None


def select_tests(tiers: list[int], pattern: str | None) -> list[TestCase]:
    tier_set = set(tiers) if tiers else {1, 2, 3, 4}
    cases = [c for c in ALL_TESTS if c.tier in tier_set]
    if pattern:
        try:
            rx = re.compile(pattern, re.I)
            cases = [
                c for c in cases if rx.search(f"tier{c.tier} {c.id} {c.feature} {c.title}")
            ]
        except re.error:
            pat_l = pattern.lower()
            cases = [
                c
                for c in cases
                if pat_l in f"tier{c.tier} {c.id} {c.feature} {c.title}".lower()
            ]
    return cases


def run_one(
    case: TestCase,
    *,
    run_root: Path,
    bin_dir: Path,
    keep_on_fail: bool,
    idx: int,
) -> TestResult:
    safe_id = re.sub(r"[^A-Za-z0-9_-]", "_", case.id)
    test_drive_dir = run_root / f"{idx:03d}_{safe_id}"
    test_drive_dir.mkdir(parents=True, exist_ok=True)
    ctx = TestContext(
        test_id=case.id,
        drive_dir=test_drive_dir,
        bin_dir=bin_dir,
        keep_on_fail=keep_on_fail,
    )
    t0 = time.monotonic()
    err_msg = ""
    passed = False
    try:
        case.fn(ctx)
        passed = True
    except TestFailure as e:
        ctx.failed = True
        err_msg = str(e)
    except Exception as e:
        ctx.failed = True
        err_msg = f"{type(e).__name__}: {e}\n{traceback.format_exc()}"
    finally:
        ctx.cleanup()
    dt = time.monotonic() - t0
    kept = test_drive_dir if (not passed and keep_on_fail and test_drive_dir.exists()) else None
    return TestResult(case=case, passed=passed, duration_s=dt, error=err_msg, kept_dir=kept)


def main() -> int:
    ap = argparse.ArgumentParser(
        prog="e2e.py",
        description="Run Plasma TUI opaque-box 4-tier E2E test suite",
    )
    ap.add_argument(
        "--tier",
        type=int,
        action="append",
        choices=[1, 2, 3, 4],
        help="Run specific tier(s) 1..4 (repeatable; default: all)",
    )
    ap.add_argument(
        "-k",
        "--filter",
        dest="pattern",
        help="Case-insensitive regex/substring filter on test ID/feature/title",
    )
    ap.add_argument(
        "--bin-dir",
        default=str(REPO_ROOT / "target/debug"),
        help="Directory containing `plasma` binary (default: target/debug)",
    )
    ap.add_argument(
        "-j",
        "--jobs",
        type=int,
        default=1,
        help="Number of parallel isolated test workers (default: 1)",
    )
    ap.add_argument(
        "--keep-on-fail",
        action="store_true",
        help="Preserve DRIVE_DIR artifacts (logs/events/provider-log) on failure",
    )
    ap.add_argument("-v", "--verbose", action="store_true", help="Print full failure details inline")
    ap.add_argument("--fail-fast", action="store_true", help="Stop scheduling new tests after first failure")
    ap.add_argument("--list", action="store_true", help="List selected tests and exit")
    args = ap.parse_args()

    cases = select_tests(args.tier or [], args.pattern)
    if args.list:
        for c in cases:
            print(f"{c.id:10s} [T{c.tier} {c.feature}] {c.title}")
        print(f"Total: {len(cases)} tests")
        return 0

    if not cases:
        print("No tests matched selection.", file=sys.stderr)
        return 1

    bin_dir = Path(args.bin_dir).resolve()
    plasma_bin = bin_dir / "plasma"
    if not plasma_bin.is_file():
        print(
            f"error: {plasma_bin} missing; build with `cargo build -p plasma-cli --bin plasma`",
            file=sys.stderr,
        )
        return 1

    base_drive = os.environ.get("DRIVE_DIR")
    if base_drive:
        Path(base_drive).mkdir(parents=True, exist_ok=True)
        run_root = Path(tempfile.mkdtemp(prefix="run-", dir=base_drive))
    else:
        run_root = Path(tempfile.mkdtemp(prefix="plasma-e2e-"))

    stop_event = threading.Event()
    print_lock = threading.Lock()

    def _on_signal(signum, _frame):
        stop_event.set()
        cleanup_all_active_sessions()
        sys.exit(128 + signum)

    signal.signal(signal.SIGINT, _on_signal)
    signal.signal(signal.SIGTERM, _on_signal)

    results: list[TestResult] = []
    t_start = time.monotonic()

    try:
        jobs = max(1, args.jobs)
        if jobs == 1:
            for i, case in enumerate(cases, 1):
                if stop_event.is_set():
                    break
                res = run_one(
                    case,
                    run_root=run_root,
                    bin_dir=bin_dir,
                    keep_on_fail=args.keep_on_fail,
                    idx=i,
                )
                results.append(res)
                status = "PASS" if res.passed else "FAIL"
                line = f"[{i:2d}/{len(cases)}] {status} {case.id:9s} ({res.duration_s:5.2f}s) {case.title}"
                print(line, flush=True)
                if not res.passed and args.verbose:
                    print(f"--- {case.id} failure ---\n{res.error}\n---", flush=True)
                if not res.passed and args.fail_fast:
                    stop_event.set()
                    break
        else:
            with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool:
                future_map: dict[concurrent.futures.Future[TestResult], tuple[int, TestCase]] = {}
                next_idx = 0
                total = len(cases)

                def _submit_next():
                    nonlocal next_idx
                    while next_idx < total and len(future_map) < jobs and not stop_event.is_set():
                        c = cases[next_idx]
                        next_idx += 1
                        fut = pool.submit(
                            run_one,
                            c,
                            run_root=run_root,
                            bin_dir=bin_dir,
                            keep_on_fail=args.keep_on_fail,
                            idx=next_idx,
                        )
                        future_map[fut] = (next_idx, c)

                _submit_next()
                done_count = 0
                while future_map:
                    done, _ = concurrent.futures.wait(
                        future_map.keys(),
                        return_when=concurrent.futures.FIRST_COMPLETED,
                    )
                    for fut in done:
                        _, c = future_map.pop(fut)
                        done_count += 1
                        res = fut.result()
                        results.append(res)
                        status = "PASS" if res.passed else "FAIL"
                        with print_lock:
                            print(
                                f"[{done_count:2d}/{total}] {status} {c.id:9s} ({res.duration_s:5.2f}s) {c.title}",
                                flush=True,
                            )
                            if not res.passed and args.verbose:
                                print(f"--- {c.id} failure ---\n{res.error}\n---", flush=True)
                        if not res.passed and args.fail_fast:
                            stop_event.set()
                    _submit_next()
    finally:
        cleanup_all_active_sessions()
        if not any(r.kept_dir for r in results):
            shutil.rmtree(run_root, ignore_errors=True)

    total_dt = time.monotonic() - t_start
    results.sort(key=lambda r: ALL_TESTS.index(r.case))
    passed_n = sum(1 for r in results if r.passed)
    failed_n = len(results) - passed_n

    print("\n=== Summary by Tier ===")
    for t in (1, 2, 3, 4):
        tr = [r for r in results if r.case.tier == t]
        if tr:
            tp = sum(1 for r in tr if r.passed)
            print(f"Tier {t}: {tp}/{len(tr)} passed")

    if failed_n:
        print("\n=== Failures ===")
        for r in results:
            if not r.passed:
                first_line = r.error.splitlines()[0] if r.error else "failed"
                print(f"FAIL {r.case.id}: {first_line}")
                if r.kept_dir:
                    print(f"  kept artifacts: {r.kept_dir}")
                if not args.verbose and r.error:
                    indented = "\n".join("  " + ln for ln in r.error.splitlines()[:12])
                    print(indented)

    print(f"\nTOTAL: {passed_n}/{len(results)} passed, {failed_n} failed in {total_dt:.2f}s")
    return 0 if failed_n == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
