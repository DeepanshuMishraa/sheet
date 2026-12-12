#!/usr/bin/env python3
"""Time whole editor benchmark processes across three document sizes. See LATENCY.md."""

import argparse
import csv
import itertools
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def launch(binary, frames):
    # Use wait4 to get this child's own CPU and peak residency. RUSAGE_CHILDREN's
    # high-water mark would also include earlier runs of the other version.
    env = dict(os.environ, SHEET_BENCH_SAMPLES="2", SHEET_BENCH_FRAMES=str(frames))
    command = [binary, "benchmarks::editor_latency", "--ignored", "--exact"]
    with tempfile.TemporaryFile() as log:
        start = time.perf_counter_ns()
        with subprocess.Popen(command, env=env, stdout=log, stderr=subprocess.STDOUT) as child:
            _, status, usage = os.wait4(child.pid, 0)
            elapsed = (time.perf_counter_ns() - start) / 1e6
            child.returncode = os.waitstatus_to_exitcode(status)
        log.seek(0)
        result = log.read()
        if child.returncode or b"1 passed; 0 failed" not in result:
            raise RuntimeError(f"Editor fixture failed for {binary}: {result[-1000:]!r}")
    cpu = (usage.ru_utime + usage.ru_stime) * 1000
    rss = usage.ru_maxrss // 1024 if sys.platform == "darwin" else usage.ru_maxrss
    return round(elapsed, 3), round(cpu, 3), rss


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", type=Path)
    parser.add_argument("head", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--runs", type=int, default=72)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    versions = [("base", args.base), ("head", args.head)]
    orders = list(itertools.permutations((1, 8, 24)))
    with args.output.open("x", newline="") as output:
        rows = csv.writer(output, lineterminator="\n")
        rows.writerow(("version", "frames", "cycles_after_eight_warmups", "launch",
                       "elapsed_ms", "process_cpu_ms", "peak_rss_kib"))
        for i in range(args.runs):
            for frames in orders[i % len(orders)]:
                for tag, path in versions:
                    rows.writerow((tag, frames, 2, i, *launch(path / "sheet-test", frames)))
            versions.reverse()
            output.flush()


if __name__ == "__main__":
    main()
