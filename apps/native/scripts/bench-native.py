#!/usr/bin/env python3
"""Run the native release fixtures with alternating build order. See LATENCY.md."""

import argparse
import csv
import math
import os
import re
import statistics
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ACTIONS = ("editor_latency", "editing", "library", "shader_frames")
LOAD = {
    "motion": [],
    "server": [],
    "editor": [],
    "burst": ["--burst"],
    "writers": ["--writers", "--cycles", "100"],
    "sessions": ["--sessions", "--frames", "8", "--cycles", "100"],
    "screenshots": ["--screenshots", "--frames", "8", "--cycles", "72"],
}


def quantiles(values):
    values = sorted(values)
    return [len(values), *(values[math.ceil(p * len(values)) - 1] / 1000 for p in (0.50, 0.95, 1))]


def run(build, output, case):
    output.mkdir(parents=True, exist_ok=True)
    log = output / (case + ".log")
    frames = output / (case + "-frames.csv")
    data = output / (case + ".csv")
    env = dict(os.environ, SHEET_BENCH_SAMPLES="100", SHEET_BENCH_FRAMES="24")
    if case in LOAD:
        command = [sys.executable, str(Path(__file__).with_name("mcp-load.py")), str(build / "sheet-mcp"), *LOAD[case]]
        if case == "motion":
            command.extend(["--motion", str(build / "sheet-tooling")])
        if case in ("editor", "burst"):
            command[2] = str(build / "sheet-test")
            command.extend(["--editor-trace", str(frames)])
        with log.open("w") as err, data.open("w") as out:
            subprocess.run(command, stdout=out, stderr=err, env=env, check=True)
    else:
        if case == "play":
            binary = build / "sheet_server-test"
            test = "tests::benchmarks::play_and_mcp_latency"
        else:
            binary = build / "sheet-test"
            test = "benchmarks::" + case
        with log.open("w") as out:
            subprocess.run([str(binary), test, "--exact", "--ignored", "--nocapture"],
                           stdout=out, stderr=subprocess.STDOUT, env=env, check=True)
        assert "1 passed; 0 failed" in log.read_text(), f"fixture missing in {log}"


def collect(folder, case):
    text = (folder / (case + ".log")).read_text()
    times = defaultdict(list)
    if case == "play":
        rows = re.findall(r"^((?:Play|HTML|MCP).+?)\s+(\d+\.\d+)\s+(\d+\.\d+)\s+(\d+\.\d+)$", text, re.M)
        assert len(rows) == 5, text[-500:]
        for name, *values in rows:
            yield (name, "ms", 100, *map(float, values))
        return
    if case in ACTIONS:
        for row in csv.reader(text.splitlines()):
            if len(row) in (2, 3) and row[1].isdigit():
                times[row[0]].append(int(row[-1]))
                if len(row) == 3:
                    times[row[0] + " action"].append(int(row[1]))
        assert times and all(len(v) == 100 for v in times.values())
    else:
        cpu, rss = re.search(r"CPU ([\d.]+) s, peak RSS ([\d.]+) MiB", text).groups()
        yield ("CPU", "s", 1, float(cpu), "", "")
        yield ("peak RSS", "MiB", 1, float(rss), "", "")
        with (folder / (case + ".csv")).open() as data:
            for r in csv.DictReader(data):
                if case == "motion":
                    times[r["gesture"]].append(int(r["frame_us"]))
                elif case in ("writers", "screenshots", "sessions"):
                    name = r.get("capture", case)
                    times[name + " call"].append(int(r["completion_us"]))
                    if r["lane"] == "0":
                        times[name + " batch"].append(int(r["batch_us"]))
                else:
                    us = int(r["scheduled_to_reply_us"])
                    times["all calls"].append(us)
                    times[r["lane"] + " " + r["tool"]].append(us)
                    times["client start lag"].append(int(r["send_lag_us"]))
        if case in ("editor", "burst"):
            with (folder / (case + "-frames.csv")).open() as data:
                for r in csv.DictReader(data):
                    if int(r["tick"]) >= 24:  # 8 warmup cycles at 160 requests/s and 60 Hz
                        times["frame work"].append(int(r["work_us"]))
                        times["frame completion"].append(int(r["delay_us"]) + int(r["work_us"]))
            frames = times["frame completion"]
            assert len(frames) == 600
            yield ("missed 60 Hz", "frames", 600, sum(us > 1e6 / 60 for us in frames), "", "")
        assert times, folder
    for name, values in times.items():
        yield (name, "ms", *quantiles(values))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("base", "head", "output"):
        parser.add_argument(arg, type=Path)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--only", nargs="+", choices=(*ACTIONS, "play", *LOAD))
    parser.add_argument("--motion", action="store_true", help="include offscreen input replay (needs the tooling builds)")
    parser.add_argument("--summarize", action="store_true", help="regenerate the summary from saved logs")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Run Python without -O to enable the benchmark assertions")
    cases = args.only or (*ACTIONS, "play", *(key for key in LOAD if key != "motion" or args.motion))
    if args.rounds < 1:
        parser.error("rounds must be positive")
    args.output.mkdir(parents=True, exist_ok=True)
    rows = []
    for i in range(args.rounds):
        for j, case in enumerate(cases):
            order = ["base", "head"]
            if (i+j) % 2:
                order.reverse()
            for tag in order:
                folder = args.output / str(i+1) / tag
                if not args.summarize:
                    print(f"Round {i+1} {case} {tag}", flush=True)
                    run(getattr(args, tag).resolve(), folder, case)
                for metric in collect(folder, case):
                    rows.append((i+1, tag, case, *metric))
            if case == "shader_frames":
                hashes = [re.findall(r"hash (\w+)", (args.output / str(i+1) / tag / (case + ".log")).read_text()) for tag in order]
                assert len(hashes[0]) == 2 and hashes[0] == hashes[1], hashes

    with (args.output / "rounds.csv").open("w", newline="") as out:
        table = csv.writer(out, lineterminator="\n")
        table.writerow(("round", "version", "case", "metric", "unit", "samples", "p50_or_value", "p95", "max"))
        table.writerows(sorted(rows))

    by_metric = defaultdict(lambda: defaultdict(list))
    for _, tag, case, name, unit, n, *values in rows:
        by_metric[(case, name, unit, n)][tag].append(values)
    with (args.output / "summary.csv").open("w", newline="") as out:
        table = csv.writer(out, lineterminator="\n")
        table.writerow(("case", "metric", "unit", "per_round", "base", "base_p95", "base_max", "head", "head_p95", "head_max"))
        for key, versions in by_metric.items():
            row = list(key)
            for tag in ("base", "head"):
                p50, p95, worst = zip(*versions[tag])
                row.extend((statistics.median(p50), statistics.median(p95) if p95[0] != "" else "", max(worst)))
            table.writerow(row)


if __name__ == "__main__":
    main()
