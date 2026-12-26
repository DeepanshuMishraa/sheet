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
import time
from collections import defaultdict
from pathlib import Path

ACTIONS = {
    "editor_latency": ("select", "resize", "save", "reload", "assets", "layers", "leave", "return"),
    "editing": ("pan", "zoom", "hit", "edit", "type", "commit", "undo", "redo"),
    "library": ("library", "palette"),
    "shader_frames": ("shader", "gallery"),
}
LOAD = {
    "motion": [],
    "thumbnails": [],
    "switches": ["--frames", "3"],
    "open_tile": ["--frames", "3", "--cycles", "20"],
    "server": [],
    "serial": ["--serial"],
    "editor": [],
    "burst": ["--burst"],
    "writers": ["--writers", "--cycles", "100"],
    "editor_writers": ["--writers", "--cycles", "40", "--rate", "32"],
    "sessions": ["--sessions", "--frames", "8", "--cycles", "100"],
    "screenshots": ["--screenshots", "--frames", "8", "--cycles", "72"],
    "sustained": ["--cycles", "2400"],
    "double_rate": ["--cycles", "400", "--rate", "320"],
    "idle": ["--sessions", "--frames", "8", "--cycles", "100"],
}
EDITOR = ("editor", "burst", "sustained", "editor_writers", "double_rate")


def sample_residency(driver, log, path):
    """Observe the editor from outside the load driver so ps stays out of its CPU total."""
    start = time.monotonic()
    with path.open("w", newline="") as output:
        rows = csv.writer(output, lineterminator="\n")
        rows.writerow(("seconds", "rss_kib"))
        pid = None
        while driver.poll() is None:
            try:
                driver.wait(timeout=1)
                break
            except subprocess.TimeoutExpired:
                pass
            if pid is None:
                match = re.search(r"server pid=(\d+)", log.read_text())
                if not match:
                    continue
                pid = match[1]
            result = subprocess.run(["ps", "-p", pid, "-o", "rss="], capture_output=True, text=True)
            if result.returncode == 0 and result.stdout.strip():
                rows.writerow((round(time.monotonic() - start, 3), int(result.stdout)))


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
        command = [sys.executable, str(Path(__file__).with_name("mcp-load.py")), str(build / "sheet-mcp"),
                   "--compare-builds", *LOAD[case]]
        if case in ("motion", "thumbnails", "open_tile"):
            command.extend(["--" + case.replace("_", "-"), str(build / "sheet-tooling")])
        if case == "idle":
            command.extend(["--idle-trace", str(output / "idle-rss.csv")])
        if case == "switches":
            command.extend(["--switches", str(build / "sheet-test")])
        if case in EDITOR:
            command[2] = str(build / "sheet-test")
            command.extend(["--editor-trace", str(frames)])
        with log.open("w") as err, data.open("w") as out:
            with subprocess.Popen(command, stdout=out, stderr=err, env=env) as driver:
                if case == "sustained":
                    sample_residency(driver, log, output / "sustained-rss.csv")
                if driver.wait():
                    raise subprocess.CalledProcessError(driver.returncode, command)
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


# The drivers emit rows in schedule order, including when replies arrive out of
# order. Verify both the size and identity of every scheduled sample.
TOOLS = ("setText", "getTreeSummary", "getComputedStyles", "getWebDocument",
         "listDesigns", "getComputedStyles", "getTreeSummary", "listPages")
SWITCHES = (
    ("open design", "first editor frame", "Layers → Assets", "Assets → Layers",
     "Layers → Assets again", "Assets → Layers again")
    + (("page switch",) * 5 + ("last page", "page switch")) * 2
    + ("component",) * 6
)
CAPTURES = ("changed", "repeat", "distinct")


def checked_rows(path, count):
    total = 0
    with path.open() as data:
        for total, row in enumerate(csv.DictReader(data), 1):
            if None in row or None in row.values():
                raise ValueError(f"{path} has an incomplete row at line {total + 1}")
            yield total - 1, row
    if total != count:
        raise ValueError(f"{path} has {total} samples, expected {count}")


def workload(folder, case):
    path = folder / (case + ".csv")
    if case == "motion":
        for i, row in checked_rows(path, 240):
            assert row["tick"] == str(48 + i) and row["gesture"] == ("pan" if i < 120 else "zoom"), (path, i)
            yield row
        return
    if case in ("switches", "thumbnails", "open_tile"):
        gestures = SWITCHES if case == "switches" else ("open from Home",)
        launches = 20 if case == "open_tile" else 10
        for i, row in checked_rows(path, launches * len(gestures)):
            sample, step = divmod(i, len(gestures))
            first = 1 if case == "open_tile" else 0
            assert row["sample"] == str(first + sample), (path, i)
            if case != "thumbnails":
                assert row["gesture"] == gestures[step], (path, i)
            yield row
        return
    options = LOAD[case]
    cycles = int(options[options.index("--cycles") + 1]) if "--cycles" in options else 200
    lanes = 16 if case in ("sessions", "idle") else 8
    batches = len(CAPTURES) if case == "screenshots" else 1
    for i, row in checked_rows(path, cycles * batches * lanes):
        batch, lane = divmod(i, lanes)
        cycle, variant = divmod(batch, batches)
        assert (row["cycle"], row["lane"]) == (str(8 + cycle), str(lane)), (path, i)
        if case == "screenshots":
            assert row["capture"] == CAPTURES[variant], (path, i)
        elif case not in ("sessions", "idle", "writers", "editor_writers"):
            assert row["tool"] == TOOLS[lane], (path, i)
        yield row


def collect(folder, case, pooled):
    log = folder / (case + ".log")
    text = log.read_text()
    times = defaultdict(list)
    if case == "idle":
        for _ in workload(folder, case):
            pass
        path = folder / "idle-rss.csv"
        readings = [row for _, row in checked_rows(path, 21)]
        assert float(readings[-1]["seconds"]) >= 20, path
        for start in (1, 16):
            rss = [int(r["rss_kib"]) / 1024 for r in readings[start:start + 5]]
            yield (f"RSS at {start}-{start + 4} s", "MiB", len(rss), round(statistics.median(rss), 1), "", "")
        used = float(readings[-1]["cpu_seconds"]) - float(readings[0]["cpu_seconds"])
        yield ("idle CPU", "s", 1, round(used, 3), "", "")
        return
    if case in ACTIONS or case == "play":
        assert "1 passed; 0 failed" in text, f"Fixture did not finish in {log}"
    if case == "play":
        rows = re.findall(r"^((?:Play|HTML|MCP).+?)\s+(\d+\.\d+)\s+(\d+\.\d+)\s+(\d+\.\d+)$", text, re.M)
        assert len(rows) == len({r[0] for r in rows}) == 5 and "100 samples," in text, log
        for name, *values in rows:
            yield (name, "ms", 100, *map(float, values))
        return
    if case in ACTIONS:
        for row in csv.reader(text.splitlines()):
            if len(row) in (2, 3) and row[1].isdigit():
                times[row[0]].append(int(row[-1]))
                if len(row) == 3:
                    times[row[0] + " action"].append(int(row[1]))
        expected = set(ACTIONS[case])
        if case != "shader_frames":
            expected.update(name + " action" for name in ACTIONS[case])
        counts = {name: len(values) for name, values in times.items()}
        if counts != dict.fromkeys(expected, 100):
            raise ValueError(f"{log} needs 100 samples for each of {sorted(expected)}, got {counts}")
    else:
        usage = re.search(r"CPU ([\d.]+) s, peak RSS ([\d.]+) MiB", text)
        if not usage:
            raise ValueError(f"{log} is missing the CPU and memory totals")
        cpu, rss = usage.groups()
        yield ("CPU", "s", 1, float(cpu), "", "")
        yield ("peak RSS", "MiB", 1, float(rss), "", "")
        for r in workload(folder, case):
            if case in ("motion", "switches", "open_tile"):
                times[r["gesture"]].append(int(r["frame_us"]))
            elif case == "thumbnails":
                times["cold snapshot"].append(int(r["snapshot_us"]))
            elif case in ("writers", "editor_writers", "screenshots", "sessions"):
                name = r.get("capture", "writers" if case == "editor_writers" else case)
                times[name + " call"].append(int(r["completion_us"]))
                if r["lane"] == "0":
                    times[name + " batch"].append(int(r["batch_us"]))
            else:
                us = int(r["scheduled_to_reply_us"])
                times["all calls"].append(us)
                times[r["lane"] + " " + r["tool"]].append(us)
                times["client start lag"].append(int(r["send_lag_us"]))
        if case in EDITOR:
            # Eight warmup cycles of eight calls at 32, 160 or 320 calls per second.
            warmup = {"editor_writers": 120, "double_rate": 12}.get(case, 24)
            trace = folder / (case + "-frames.csv")
            count = 7200 if case == "sustained" else 600
            for tick, r in checked_rows(trace, warmup + count):
                assert int(r["tick"]) == tick, (trace, tick)
                if tick >= warmup:
                    times["frame work"].append(int(r["work_us"]))
                    times["frame completion"].append(int(r["delay_us"]) + int(r["work_us"]))
            frames = times["frame completion"]
            yield ("missed 60 Hz", "frames", len(frames), sum(us > 1e6 / 60 for us in frames), "", "")
        if case == "sustained":
            with (folder / "sustained-rss.csv").open() as data:
                readings = [(float(r["seconds"]), int(r["rss_kib"])) for r in csv.DictReader(data)]
            # Fixed windows leave startup and process shutdown outside the samples.
            for start in (10, 40, 70, 100):
                window = [rss / 1024 for at, rss in readings if start <= at < start + 15]
                assert len(window) >= 10, (folder / "sustained-rss.csv", start, len(window))
                yield (f"RSS at {start}-{start + 15} s", "MiB", 1, round(statistics.median(window), 1), "", "")
        assert times, folder
    for name, values in times.items():
        if name in ("frame work", "frame completion", "all calls"):
            pooled[name].extend(values)
        yield (name, "ms", *quantiles(values))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("base", "head", "output"):
        parser.add_argument(arg, type=Path)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--only", nargs="+", choices=(*ACTIONS, "play", *LOAD))
    parser.add_argument("--motion", action="store_true", help="include offscreen input replay and cold image catalogs (needs the tooling builds)")
    parser.add_argument("--summarize", action="store_true", help="regenerate the summary from saved logs")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Run Python without -O to enable the benchmark assertions")
    loads = (k for k in LOAD if k not in ("sustained", "double_rate", "idle", "open_tile", "serial") and (k not in ("motion", "thumbnails") or args.motion))
    cases = args.only or (*ACTIONS, "play", *loads)
    if args.rounds < 1:
        parser.error("rounds must be positive")
    args.output.mkdir(parents=True, exist_ok=True)
    if len(set(cases)) != len(cases):
        parser.error("Pass each benchmark case only once")
    rows = []
    expected_metrics = {}
    tails = defaultdict(lambda: defaultdict(list))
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
                metrics = list(collect(folder, case, tails[case, tag]))
                shape = {(name, unit, n) for name, unit, n, *_ in metrics}
                if len(shape) != len(metrics) or expected_metrics.setdefault(case, shape) != shape:
                    source = folder / (case + (".csv" if case in LOAD else ".log"))
                    raise ValueError(f"{source} has inconsistent metrics, units or sample counts")
                rows.extend((i+1, tag, case, *metric) for metric in metrics)
            if case == "shader_frames":
                hashes = [re.findall(r"hash (\w+)", (args.output / str(i+1) / tag / (case + ".log")).read_text()) for tag in order]
                assert len(hashes[0]) == 2 and hashes[0] == hashes[1], hashes
            if case == "thumbnails":
                digests = set()
                for tag in order:
                    with (args.output / str(i+1) / tag / "thumbnails.csv").open() as data:
                        samples = [r["tiles_sha256"] for r in csv.DictReader(data)]
                        assert len(samples) == 10
                        digests.update(samples)
                assert len(digests) == 1, digests

    with (args.output / "rounds.csv").open("w", newline="") as out:
        table = csv.writer(out, lineterminator="\n")
        table.writerow(("round", "version", "case", "metric", "unit", "samples", "p50_or_value", "p95", "max"))
        table.writerows(sorted(rows))

    with (args.output / "tails.csv").open("w", newline="") as out:
        table = csv.writer(out, lineterminator="\n")
        table.writerow(("case", "version", "metric", "samples", "p99_ms", "p99_9_ms", "max_ms",
                        "over_1_60_s", "over_2_60_s", "over_3_60_s"))
        for (case, tag), metrics in sorted(tails.items()):
            for name, samples in sorted(metrics.items()):
                samples.sort()
                n = len(samples)
                p99 = samples[math.ceil(n * .99) - 1] / 1000
                p999 = samples[math.ceil(n * .999) - 1] / 1000 if n >= 1000 else ""
                counts = (sum(us * 60 > k * 1_000_000 for us in samples) for k in (1, 2, 3))
                table.writerow((case, tag, name, n, p99, p999, samples[-1] / 1000, *counts))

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
