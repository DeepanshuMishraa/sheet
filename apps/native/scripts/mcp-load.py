#!/usr/bin/env python3
"""Exercise a release sheet-mcp over loopback. See LATENCY.md for the workload."""

import argparse
import csv
import hashlib
import http.client
import json
import math
import os
import re
import resource
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor


def contended_writes(tool, design, revision, root, nodes, cycles):
    """Eight sessions start from the same revision and edit disjoint text nodes.

    Each client retries only its own stable transaction against the returned CAS
    revision. Validate every committed revision, final text and duplicate response.
    """
    targets = {v.get("text"): k for k, v in nodes.items() if v.get("kind") == "text"}
    ids = [targets[f"Item 0-{lane}"] for lane in range(8)]
    out = csv.writer(sys.stdout)
    out.writerow(("cycle", "lane", "attempts", "completion_us", "batch_us"))
    with ThreadPoolExecutor(max_workers=8) as pool:
        for cycle in range(cycles + 8):
            txs = [dict(id=f"bench-{cycle}-{lane}", label="Edit item", operations=[{
                "type": "node.patch", "id": node,
                "patch": {"kind": "text", "text": f"Updated {cycle}-{lane}."},
            }]) for lane, node in enumerate(ids)]
            start = None

            def release():
                nonlocal start
                start = time.perf_counter()

            barrier = threading.Barrier(8, action=release)

            def writer(lane):
                expected = revision
                barrier.wait(timeout=10)
                for attempt in range(1, 9):
                    end, result = tool(lane, "applyWebTransaction", designId=design,
                                       expectedRevision=expected, transaction=txs[lane])
                    if result["applied"]:
                        assert not result.get("duplicate") and result["revision"] == expected + 1
                        assert ids[lane] in result["changedNodeIds"]
                        return result["revision"], attempt, round((end - start) * 1e6)
                    assert result["reason"] == "stale" and result["revision"] > expected
                    expected = result["revision"]
                raise AssertionError("a writer never committed")

            results = list(pool.map(writer, range(8)))
            assert sorted(r[0] for r in results) == list(range(revision + 1, revision + 9))
            # Replaying the same ID must succeed at the original revision, even
            # after other sessions committed. The next read must see all edits.
            _, duplicate = tool(0, "applyWebTransaction", designId=design,
                                expectedRevision=revision, transaction=txs[0])
            assert duplicate["duplicate"] and duplicate["revision"] == results[0][0]
            revision += 8
            _, after = tool(0, "getWebDocument", designId=design, rootId=root)
            assert after["revision"] == revision
            for lane, node in enumerate(ids):
                assert after["document"]["nodes"][node]["text"] == f"Updated {cycle}-{lane}."
            if cycle >= 8:
                batch = max(r[2] for r in results)
                for lane, (_, attempts, us) in enumerate(results):
                    out.writerow((cycle, lane, attempts, us, batch))


def run(port, frames, cycles, rate, editor, burst, writers):
    def rpc(method, params, session=None):
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
        headers = {"Content-Type": "application/json", "Connection": "close"}
        if session:
            headers["Mcp-Session-Id"] = session
        try:
            body = json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params))
            conn.request("POST", "/mcp", body, headers)
            response = conn.getresponse()
            data = response.read()
            end = time.perf_counter()
            assert response.status == 200, data[:200]
            result = json.loads(data)["result"]
            if not session:
                return response.getheader("Mcp-Session-Id")
            assert not result["isError"], result["content"][0]["text"][:250]
            return end, json.loads(result["content"][0]["text"])
        finally:
            conn.close()

    sessions = [rpc("initialize", {"clientInfo": {"name": f"Agent {i}"}}) for i in range(8)]
    assert all(sessions) and len(set(sessions)) == 8

    def tool(index, method, **arguments):
        return rpc("tools/call", dict(name=method, arguments=arguments), sessions[index])

    design = tool(0, "createDesign", name="Catalog")[1]["id"]
    html = "<style>main{display:grid;grid-template-columns:repeat(3,1fr);gap:8px}" \
           "article{background:#efefef;padding:8px}h2{font-size:16px}</style>"
    for frame in range(frames):
        html += "<main style='width:960px;height:800px;overflow:hidden'>"
        for card in range(24):
            html += f"<article><h2>Item {frame}-{card}</h2><p>In stock · {card} units</p></article>"
        html += "</main>"
    seed = tool(0, "writeHtml", designId=design, html=html)[1]
    root = seed["rootIds"][0]
    nodes = tool(0, "getWebDocument", designId=design)[1]["document"]["nodes"]
    assert len(nodes) == 121 * frames
    text = next(k for k, v in nodes.items() if v.get("text") == "Item 0-0")
    cards = sorted((v["order"], k) for k, v in nodes.items() if v.get("parentId") == root)
    ids = [k for _, k in cards[:20]]
    print(f"{len(nodes)} nodes, html sha256={hashlib.sha256(html.encode()).hexdigest()}", file=sys.stderr)

    if writers:
        return contended_writes(tool, design, seed["revision"], root, nodes, cycles)

    def request(i, due):
        lane = i % 8
        cycle = i // 8
        name, args = [
            ("setText", dict(nodeId=text, text=f"Updated {cycle}.")),
            ("getTreeSummary", dict(rootId=root)),
            ("getComputedStyles", dict(nodeIds=ids)),
            ("getWebDocument", dict(rootId=root)),
            ("listDesigns", {}),
            ("getComputedStyles", dict(nodeIds=ids[::-1])),
            ("getTreeSummary", dict(depth=40)),
            ("listPages", {}),
        ][lane]
        if name != "listDesigns":
            args["designId"] = design
        sent = time.perf_counter()
        end, result = tool(lane, name, **args)
        if name == "listDesigns":
            assert result[0]["id"] == design
        else:
            version = result["revision"] - seed["revision"] - 1
            marker = f"Updated {version}." if version >= 0 else "Item 0-0"
            if name == "setText":
                assert result["applied"] and version == cycle
            elif name == "getTreeSummary":
                assert marker in result["outline"]
            elif name == "getComputedStyles":
                assert len(result["nodes"]) == 20 and result["nodes"][ids[0]]["box"]
            elif name == "getWebDocument":
                assert result["document"]["nodes"][text]["text"] == marker
        return cycle, lane, name, round((sent - due) * 1e6), round((end - due) * 1e6)

    if editor:
        ticks = max(1, int((cycles + 8) * 8 / rate * 60))
        print(design, ticks, sep="\n", file=editor.stdin, flush=True)
        line = editor.stderr.readline()
        if line.strip() != "editor ready":
            raise RuntimeError(line or "Editor exited during setup")

    # Issue calls on a fixed clock. A slow reply must not delay scheduling the next one.
    with ThreadPoolExecutor(max_workers=32) as pool:
        start = time.perf_counter()
        jobs = []
        for i in range((cycles + 8) * 8):
            due = start + (i // 8 * 8 if burst else i) / rate
            while (remaining := due - time.perf_counter()) > 0:
                time.sleep(min(remaining, 0.001))
            jobs.append(pool.submit(request, i, due))
        out = csv.writer(sys.stdout)
        out.writerow(("cycle", "lane", "tool", "send_lag_us", "scheduled_to_reply_us"))
        for job in jobs:
            row = job.result()
            if row[0] >= 8:
                out.writerow(row)
    if editor:
        print(seed["revision"] + cycles + 8, file=editor.stdin, flush=True)
        if editor.wait(timeout=60):
            raise RuntimeError(editor.stderr.read())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--cycles", type=int, default=200)
    parser.add_argument("--rate", type=int, default=160)
    parser.add_argument("--writers", action="store_true", help="race eight writers per cycle, including CAS retries")
    parser.add_argument("--burst", action="store_true", help="issue all eight clients together each cycle at the same average rate")
    parser.add_argument("--frames", type=int, default=24)
    parser.add_argument("--editor-trace", metavar="CSV", help="run the Sheet test binary with the editor open and save frame times")
    args = parser.parse_args()
    if args.writers and (args.burst or args.editor_trace):
        parser.error("--writers uses its own barrier and cannot run with --burst or --editor-trace")
    if not 1 <= args.frames <= 40 or not math.isfinite(args.rate) or args.rate <= 0 or args.cycles <= 0:
        parser.error("Use 1–40 frames and positive cycles and rate")
    with tempfile.TemporaryDirectory() as data:
        env = dict(os.environ, SHEET_DATA_DIR=data, SHEET_MCP_ADDR="127.0.0.1:0")
        command = [args.binary]
        if args.editor_trace:
            command.extend(["benchmarks::editor_during_mcp", "--exact", "--ignored", "--nocapture"])
            env["SHEET_BENCH_TRACE"] = os.path.abspath(args.editor_trace)
        with subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                              stderr=subprocess.PIPE, text=True) as server:
            try:
                line = server.stderr.readline()
                match = re.search(r"http://127\.0\.0\.1:(\d+)/mcp", line)
                if not match:
                    raise RuntimeError(line)
                print(f"server pid={server.pid}", file=sys.stderr, flush=True)
                run(int(match[1]), args.frames, args.cycles, args.rate, server if args.editor_trace else None, args.burst, args.writers)
            finally:
                if server.poll() is None:
                    server.terminate()
                    try:
                        server.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        server.kill()
                        server.wait()
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    mib = usage.ru_maxrss / (1024 ** 2 if sys.platform == "darwin" else 1024)
    target = "editor + server" if args.editor_trace else "server"
    print(f"{target} CPU {usage.ru_utime + usage.ru_stime:.3f} s, peak RSS {mib:.1f} MiB", file=sys.stderr)


if __name__ == "__main__":
    main()
