#!/usr/bin/env python3
"""Exercise a release sheet-mcp over loopback. See LATENCY.md for the workload."""

import argparse
import base64
import csv
import hashlib
import http.client
import json
import math
import os
import queue
import re
import resource
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor


def comparison_uses_legacy_tools(catalog):
    names = {entry["name"] for entry in catalog["tools"]}
    if "design" in names:
        return False
    if "createDesign" in names:
        return True
    raise RuntimeError("The comparison binary does not advertise an MCP design tool")


def tool_params(method, arguments, legacy=False):
    # Only the historical latency comparison uses the pre-grouping wire format.
    if legacy and "op" in arguments:
        arguments = arguments.copy()
        method = arguments.pop("op")
    return dict(name=method, arguments=arguments)


def contended_writes(tool, design, revision, root, nodes, cycles, period=None):
    """Eight sessions start from the same revision and edit disjoint text nodes.

    Each client retries only its own stable transaction against the returned CAS
    revision. Validate every committed revision, final text and duplicate response.
    """
    targets = {v.get("text"): k for k, v in nodes.items() if v.get("kind") == "text"}
    ids = [targets[f"Item 0-{lane}"] for lane in range(8)]
    out = csv.writer(sys.stdout)
    out.writerow(("cycle", "lane", "attempts", "completion_us", "batch_us"))
    epoch = time.perf_counter()
    with ThreadPoolExecutor(max_workers=8) as pool:
        for cycle in range(cycles + 8):
            due = epoch + cycle * period if period is not None else None
            if due is not None:
                time.sleep(max(0, due - time.perf_counter()))
            txs = [dict(id=f"bench-{cycle}-{lane}", label="Edit item", operations=[{
                "type": "node.patch", "id": node,
                "patch": {"kind": "text", "text": f"Updated {cycle}-{lane}."},
            }]) for lane, node in enumerate(ids)]
            start = None

            def release():
                nonlocal start
                start = due if due is not None else time.perf_counter()

            barrier = threading.Barrier(8, action=release)

            def writer(lane):
                expected = revision
                barrier.wait(timeout=10)
                for attempt in range(1, 9):
                    end, result = tool(lane, "edit", op="applyWebTransaction", designId=design,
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
            _, duplicate = tool(0, "edit", op="applyWebTransaction", designId=design,
                                expectedRevision=revision, transaction=txs[0])
            assert duplicate["duplicate"] and duplicate["revision"] == results[0][0]
            revision += 8
            _, after = tool(0, "inspect", op="getWebDocument", designId=design, rootId=root)
            assert after["revision"] == revision
            for lane, node in enumerate(ids):
                assert after["document"]["nodes"][node]["text"] == f"Updated {cycle}-{lane}."
            if cycle >= 8:
                batch = max(r[2] for r in results)
                for lane, (_, attempts, us) in enumerate(results):
                    out.writerow((cycle, lane, attempts, us, batch))


def screenshots(tool, design, revision, roots, text, cycles):
    """Exercise changed and unchanged captures plus independent crops under load."""
    out = csv.writer(sys.stdout)
    out.writerow(("cycle", "lane", "capture", "completion_us", "batch_us"))
    previous = None
    with ThreadPoolExecutor(max_workers=8) as pool:
        for cycle in range(cycles + 8):
            _, applied = tool(0, "setText", designId=design, nodeId=text, text=f"Updated {cycle}.")
            revision += 1
            assert applied["applied"] and applied["revision"] == revision
            for kind in ("changed", "repeat", "distinct"):
                start = None

                def release():
                    nonlocal start
                    start = time.perf_counter()

                barrier = threading.Barrier(8, action=release)

                def capture(lane):
                    # Vary the width for independent crops to include a cold draw
                    # even when a frame was the target of the preceding burst.
                    distinct = kind == "distinct"
                    root = roots[lane if distinct else 0]
                    barrier.wait(timeout=10)
                    end, (meta, digest) = tool(lane, "getWebScreenshot", designId=design,
                                               rootId=root, width=1441 if distinct else 1440)
                    assert meta["revision"] == revision and meta["target"]["rootId"] == root
                    assert (meta["width"], meta["height"]) == (960, 800)
                    return round((end - start) * 1e6), digest

                rows = list(pool.map(capture, range(8)))
                hashes = {digest for _, digest in rows}
                if kind == "changed":
                    assert len(hashes) == 1 and hashes != previous
                    previous = hashes
                elif kind == "repeat":
                    assert hashes == previous
                else:
                    assert len(hashes) == 8
                if cycle >= 8:
                    batch = max(us for us, _ in rows)
                    for lane, (us, _) in enumerate(rows):
                        out.writerow((cycle, lane, kind, us, batch))


def session_churn(rpc, call, setup_session, html, cycles):
    """Start and close 16 MCP clients per wave across four independent designs."""
    designs = []
    for i in range(4):
        design = call(setup_session, "design", op="createDesign", name=f"Catalog {i}")[1]["id"]
        seed = call(setup_session, "writeHtml", designId=design, html=html)[1]
        root = seed["rootIds"][0]
        nodes = call(setup_session, "inspect", op="getWebDocument", designId=design)[1]["document"]["nodes"]
        text = next(k for k, v in nodes.items() if v.get("text") == "Item 0-0")
        designs.append((design, seed["revision"], root, text))
    rpc("disconnect", None, setup_session)

    out = csv.writer(sys.stdout)
    out.writerow(("cycle", "lane", "completion_us", "batch_us"))
    with ThreadPoolExecutor(max_workers=16) as pool:
        for cycle in range(cycles + 8):
            start = None

            def release():
                nonlocal start
                start = time.perf_counter()

            barrier = threading.Barrier(16, action=release)

            def visit(lane):
                ix, op = divmod(lane, 4)
                design, first, root, text = designs[ix]
                name, kwargs = [
                    ("setText", dict(nodeId=text, text=f"Catalog {ix} revision {cycle}.")),
                    ("inspect", dict(op="getTreeSummary", rootId=root)),
                    ("inspect", dict(op="getComputedStyles", nodeIds=[root])),
                    ("inspect", dict(op="getWebDocument", rootId=root)),
                ][op]
                barrier.wait(timeout=10)
                session = rpc("initialize", {"clientInfo": {"name": "Codex"}})
                assert session
                try:
                    _, result = call(session, name, designId=design, **kwargs)
                    revision = result["revision"] - first - 1
                    assert revision in (cycle - 1, cycle)
                    marker = f"Catalog {ix} revision {revision}." if revision >= 0 else "Item 0-0"
                    if op == 0:
                        assert result["applied"] and revision == cycle
                    elif op == 1:
                        assert marker in result["outline"]
                    elif op == 2:
                        assert result["nodes"][root]["box"]
                    else:
                        assert result["document"]["nodes"][text]["text"] == marker
                finally:
                    end = rpc("disconnect", None, session)
                return session, round((end - start) * 1e6)

            results = list(pool.map(visit, range(16)))
            assert len({sid for sid, _ in results}) == 16
            if cycle >= 8:
                batch = max(us for _, us in results)
                for lane, (_, us) in enumerate(results):
                    out.writerow((cycle, lane, us, batch))


def motion(binary, data, env, design):
    """Exercise actual wheel and magnification events, including offscreen rendering."""
    from pathlib import Path

    script = Path(data) / "events.json"
    trace = Path(data) / "trace.jsonl"
    events = []
    for i in range(288):
        # Pan in both axes, then zoom around the middle of the viewport and back.
        event = dict(t=(i + 0.5) / 60, x=710, y=365)
        if i < 168:
            event.update(type="wheel", dx=12 * math.cos(i / 21), dy=6 * math.sin(i / 13))
        else:
            event.update(type="magnify", delta=0.025 if i < 228 else 1 / 1.025 - 1)
        events.append(event)
    script.write_text(json.dumps(events))
    subprocess.run([
        binary, "--snap", str(Path(data) / "last.png"), "--scene", "editor",
        "--frames", "288", "--fps", "60", "--size", "1440x900", "--scale", "2",
        "--script", str(script), "--trace", str(trace),
    ], env=dict(env, SHEET_SCENE_DESIGN=design), check=True, timeout=120, stdout=sys.stderr)
    out = csv.writer(sys.stdout)
    out.writerow(("tick", "gesture", "frame_us"))
    camera = None
    poses = {"pan": set(), "zoom": set()}
    tick = 0
    with trace.open() as rows:
        for row in rows:
            frame = json.loads(row)
            if "quality" not in frame:
                continue
            for node in frame.get("m", []):
                if node["nm"].endswith("/canvas/camera"):
                    camera = node["id"]
            if tick >= 48:
                gesture = "pan" if tick < 168 else "zoom"
                for change in frame.get("e", []):
                    if change[0] == camera:
                        poses[gesture].add(tuple(change[1:5]))
                out.writerow((tick, gesture, round(frame["quality"]["cpu_ms"] * 1000)))
            tick += 1
    assert tick == 288 and all(len(v) > 60 for v in poses.values()), (tick, {k: len(v) for k, v in poses.items()})


def seed_thumbnails(tool):
    """Twelve distinct 2048 × 1536 RGB PNGs, with no network or image library."""
    import struct
    import zlib

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    width, height = 2048, 1536
    header = chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
    for i in range(12):
        rows = (b"\0" + bytes((i * 21, y // 8, 192 - y // 8)) * width for y in range(height))
        pixels = chunk(b"IDAT", zlib.compress(b"".join(rows), level=1))
        png = b"\x89PNG\r\n\x1a\n" + header + pixels + chunk(b"IEND", b"")
        src = "data:image/png;base64," + base64.b64encode(png).decode("ascii")
        design = tool(0, "design", op="createDesign", name=f"Picture {i}")[1]["id"]
        html = ('<main style="width:960px;height:720px;overflow:hidden">'
                f'<img src="{src}" style="display:block;width:960px;height:720px"></main>')
        _, seed = tool(0, "writeHtml", designId=design, html=html)
        assert seed["revision"] == 1


def thumbnails(binary, data, env, cycles):
    """Start a fresh tooling process per sample with no on-disk thumbnails."""
    from contextlib import closing
    from pathlib import Path
    import sqlite3

    out = csv.writer(sys.stdout)
    out.writerow(("sample", "snapshot_us", "tiles_sha256"))
    with closing(sqlite3.connect(Path(data) / "sheet.db")) as source:
        for i in range(cycles):
            with tempfile.TemporaryDirectory() as copy:
                root = Path(copy)
                with closing(sqlite3.connect(root / "sheet.db")) as db:
                    source.backup(db)
                snap = root / "home.png"
                start = time.perf_counter()
                subprocess.run([binary, "--snap", str(snap), "--scene", "home-light", "--settle"],
                               env=dict(env, SHEET_DATA_DIR=copy), check=True, timeout=90, stdout=sys.stderr)
                elapsed = time.perf_counter() - start
                assert snap.stat().st_size > 0
                hashes = set()
                for tile in (root / "thumbnails").glob("*.png"):
                    png = tile.read_bytes()
                    assert png.startswith(b"\x89PNG\r\n\x1a\n")
                    hashes.add(hashlib.sha256(png).digest())
                assert len(hashes) == 12, f"expected twelve distinct thumbnails, got {len(hashes)}"
                out.writerow((i, round(elapsed * 1e6), hashlib.sha256(b"".join(sorted(hashes))).hexdigest()))


def warm_thumbnail(root, design):
    """Check the exact 2x RGBA tile that Home will read for this catalog."""
    from contextlib import closing
    import sqlite3
    import struct
    import zlib

    with closing(sqlite3.connect((root / "sheet.db").as_uri() + "?mode=ro", uri=True)) as db:
        revision, = db.execute("SELECT revision FROM design WHERE id = ?", (design,)).fetchone()
        if db.execute("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'asset_clock'").fetchone():
            stamp, = db.execute("SELECT stamp FROM asset_clock WHERE id = 1").fetchone()
        else:
            # The baseline derived its stamp from count, creation times and sizes.
            # This fixture has no assets, so all three terms are zero.
            assert not db.execute("SELECT 1 FROM asset LIMIT 1").fetchone()
            stamp = 0
    path = root / "thumbnails" / f"{design}@{revision}-{stamp}.png"
    try:
        png = path.read_bytes()
        assert png.startswith(b"\x89PNG\r\n\x1a\n")
        assert png[12:29] == b"IHDR" + struct.pack(">IIBBBBB", 768, 496, 8, 6, 0, 0, 0)
        payload = bytearray()
        offset = 8
        while offset < len(png):
            length, kind = struct.unpack_from(">I4s", png, offset)
            end = offset + 8 + length
            crc, = struct.unpack_from(">I", png, end)
            assert zlib.crc32(png[offset + 4:end]) == crc
            if kind == b"IDAT":
                payload.extend(png[offset + 8:end])
            offset = end + 4
            if kind == b"IEND":
                break
        assert kind == b"IEND" and offset == len(png)
        assert len(zlib.decompress(payload)) == (768 * 4 + 1) * 496
    except (OSError, AssertionError, struct.error, zlib.error) as exc:
        raise RuntimeError(f"Warm Home needs a saved, readable thumbnail at {path}") from exc
    return path


def open_tile(binary, data, env, design, cycles):
    """Time a press on an existing design tile through its first editor frame."""
    from pathlib import Path

    script = Path(data) / "open.json"
    trace = Path(data) / "open.jsonl"
    # Move, down and up between two ticks. The next frame must have the editor camera.
    script.write_text(json.dumps([
        dict(t=7.5 / 60, type="click", hold=0.001, key=f"tile/{design}"),
    ]))
    out = csv.writer(sys.stdout)
    out.writerow(("sample", "gesture", "frame_us"))
    for i in range(cycles + 1):
        subprocess.run([
            binary, "--snap", str(Path(data) / "editor.png"), "--scene", "home-light",
            "--frames", "11", "--fps", "60", "--size", "1440x900", "--scale", "2",
            "--script", str(script), "--trace", str(trace),
        ], env=env, check=True, timeout=90, stdout=sys.stderr)
        with trace.open() as rows:
            frames = [f for f in map(json.loads, rows) if "quality" in f]
        camera = [k for k, frame in enumerate(frames) for n in frame.get("m", [])
                  if n["nm"].endswith("/canvas/camera")]
        assert len(frames) == 11 and camera and camera[0] == 8, (len(frames), camera)
        if not i:
            tile = warm_thumbnail(Path(data), design)
            saved = tile.stat()
            continue
        # A decode miss can redraw the thumbnail during a measured launch.
        current = tile.stat()
        if not os.path.samestat(saved, current) or current.st_mtime_ns != saved.st_mtime_ns:
            raise RuntimeError(f"Warm Home unexpectedly regenerated {tile} during sample {i}")
        out.writerow((i, "open from Home", round(frames[8]["quality"]["cpu_ms"] * 1000)))


def seed_switches(tool, html):
    """Feed the original bench_switches test a public, deterministic stress fixture."""
    design = tool(0, "design", op="createDesign", name="Switches")[1]["id"]
    pages = [None]
    for i in range(6):
        if i:
            page = tool(0, "design", op="createPage", designId=design, name=f"Page {i+1}")[1]["pageId"]
            pages.append(page)
        seed = tool(0, "writeHtml", designId=design, html=html, pageId=pages[i])[1]

    def element(key, order, attributes, styles):
        return dict(kind="element", id=key, parentId=None, order=order, tag="div",
                    namespace="html", attributes=attributes, styles=styles)

    ops = []
    for i, page in enumerate(pages):
        key = f"component_{i}"
        root = element(f"master_{i}", 0, {}, dict(width="64px", height="40px", background="#7238e8"))
        component = dict(id=key, name=f"Badge{i}", templateRootIds=[root["id"]])
        ops.append(dict(type="component.define", component=component, template=[root]))
        ops.append(dict(type="instance.create", componentId=key, parentId=page, order=10))
    for i in range(7, 1006):
        page = element(f"page_{i}", 100 + i, {"data-sheet-page": f"Page {i}"},
                       dict(position="relative", width="1440px", height="900px", overflow="hidden"))
        ops.append(dict(type="node.insert", node=page))
    tx = dict(id="switch-catalog", label="Pages and badges", operations=ops)
    _, result = tool(0, "edit", op="applyWebTransaction", designId=design,
                     expectedRevision=seed["revision"], transaction=tx)
    assert result["applied"]
    _, doc = tool(0, "inspect", op="getWebDocument", designId=design)
    nodes = doc["document"]["nodes"]
    instances = doc["document"]["instances"]
    assert len(instances) == 6
    assert {nodes[x["rootId"]].get("parentId") for x in instances.values()} == set(pages)
    assert sum("data-sheet-page" in node.get("attributes", {}) for node in nodes.values()) == 1004
    print(f'{len(nodes)} nodes, 1005 pages, six components', file=sys.stderr)
    return design


def switches(binary, data, env, design, cycles):
    out = csv.writer(sys.stdout)
    out.writerow(("sample", "gesture", "frame_us"))
    for i in range(cycles):
        result = subprocess.run([binary, "editor_view::tests::bench_switches", "--ignored", "--exact", "--nocapture"],
                                capture_output=True, text=True, timeout=90, check=True,
                                env=dict(env, SHEET_BENCH_DIR=data, SHEET_BENCH_DESIGN=design))
        assert "1 passed; 0 failed" in result.stdout
        steps = re.findall(r"^([^\t\n]+)\t(\d+\.\d+) ms$", result.stderr, re.M)
        assert len(steps) == 26 and ("page 1005" in dict(steps)), result.stderr[-1200:]
        for label, ms in steps:
            if label.startswith("page "):
                label = "last page" if label.startswith("page 1005") else "page switch"
            elif label.startswith("component "):
                label = "component"
            out.writerow((i, label, round(float(ms) * 1000)))


class ChildSignals:
    """Drain diagnostics throughout the run, even when no handshake is pending."""

    def __init__(self, stderr):
        self.handshakes = queue.SimpleQueue()
        self.reader = threading.Thread(target=self.drain, args=(stderr,), daemon=True)
        self.reader.start()

    def drain(self, stderr):
        try:
            for line in stderr:
                match = re.search(r"http://127\.0\.0\.1:(\d+)/mcp", line)
                if match:
                    self.handshakes.put(("MCP URL", int(match[1])))
                elif line.strip() == "editor ready":
                    self.handshakes.put(("editor ready", None))
                else:
                    print(line, end="", file=sys.stderr, flush=True)
        finally:
            self.handshakes.put(("end of stderr", None))

    def expect(self, signal, timeout=30):
        try:
            name, value = self.handshakes.get(timeout=timeout)
        except queue.Empty:
            raise TimeoutError(f"Timed out after {timeout}s waiting for {signal}") from None
        if name != signal:
            raise RuntimeError(f"Waiting for {signal}, received {name}")
        return value


def run(port, args, editor, signals):
    frames, cycles, rate = args.frames, args.cycles, args.rate

    def rpc(method, params, session=None):
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
        headers = {"Content-Type": "application/json", "Connection": "close"}
        if session:
            headers["Mcp-Session-Id"] = session
        try:
            if method == "disconnect":
                conn.request("DELETE", "/mcp", headers=headers)
                response = conn.getresponse()
                response.read()
                assert response.status == 200
                return time.perf_counter()
            body = json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params))
            conn.request("POST", "/mcp", body, headers)
            response = conn.getresponse()
            data = response.read()
            end = time.perf_counter()
            assert response.status == 200, data[:200]
            result = json.loads(data)["result"]
            if method == "initialize":
                return response.getheader("Mcp-Session-Id")
            if method == "tools/list":
                return result
            assert not result["isError"], result["content"][0]["text"][:250]
            if result["content"][0]["type"] == "image":
                png = base64.b64decode(result["content"][0]["data"], validate=True)
                assert png.startswith(b"\x89PNG\r\n\x1a\n")
                meta = json.loads(result["content"][1]["text"])
                assert int.from_bytes(png[16:20], "big") == meta["width"]
                assert int.from_bytes(png[20:24], "big") == meta["height"]
                return end, (meta, hashlib.sha256(png).digest())
            return end, json.loads(result["content"][0]["text"])
        finally:
            conn.close()

    legacy = args.compare_builds and comparison_uses_legacy_tools(rpc("tools/list", {}))
    count = 1 if args.sessions or args.motion or args.thumbnails or args.switches or args.open_tile else 8
    sessions = [rpc("initialize", {"clientInfo": {"name": f"Agent {i}"}}) for i in range(count)]
    assert all(sessions) and len(set(sessions)) == count

    def call(session, method, **arguments):
        return rpc("tools/call", tool_params(method, arguments, legacy), session)

    def tool(index, method, **arguments):
        return call(sessions[index], method, **arguments)

    if args.thumbnails:
        return seed_thumbnails(tool)

    html = "<style>main{display:grid;grid-template-columns:repeat(3,1fr);gap:8px}" \
           "article{background:#efefef;padding:8px}h2{font-size:16px}</style>"
    for frame in range(frames):
        html += "<main style='width:960px;height:800px;overflow:hidden'>"
        for card in range(24):
            html += f"<article><h2>Item {frame}-{card}</h2><p>In stock · {card} units</p></article>"
        html += "</main>"
    if args.switches or args.open_tile:
        return seed_switches(tool, html)
    if args.sessions:
        return session_churn(rpc, call, sessions[0], html, cycles)
    design = tool(0, "design", op="createDesign", name="Catalog")[1]["id"]
    seed = tool(0, "writeHtml", designId=design, html=html)[1]
    root = seed["rootIds"][0]
    nodes = tool(0, "inspect", op="getWebDocument", designId=design)[1]["document"]["nodes"]
    assert len(nodes) == 121 * frames
    text = next(k for k, v in nodes.items() if v.get("text") == "Item 0-0")
    cards = sorted((v["order"], k) for k, v in nodes.items() if v.get("parentId") == root)
    ids = [k for _, k in cards[:20]]
    print(f"{len(nodes)} nodes, html sha256={hashlib.sha256(html.encode()).hexdigest()}", file=sys.stderr)

    if args.motion:
        return design
    if args.screenshots:
        return screenshots(tool, design, seed["revision"], seed["rootIds"], text, cycles)

    def request(i, due):
        lane = i % 8
        cycle = i // 8
        name, args = [
            ("setText", dict(nodeId=text, text=f"Updated {cycle}.")),
            ("inspect", dict(op="getTreeSummary", rootId=root)),
            ("inspect", dict(op="getComputedStyles", nodeIds=ids)),
            ("inspect", dict(op="getWebDocument", rootId=root)),
            ("context", dict(op="listDesigns")),
            ("inspect", dict(op="getComputedStyles", nodeIds=ids[::-1])),
            ("inspect", dict(op="getTreeSummary", depth=40)),
            ("context", dict(op="listPages")),
        ][lane]
        # Label the workload by operation, independent of the wire tool name.
        operation = args.get("op", name)
        if operation != "listDesigns":
            args["designId"] = design
        sent = time.perf_counter()
        end, result = tool(lane, name, **args)
        if operation == "listDesigns":
            assert result[0]["id"] == design
        else:
            version = result["revision"] - seed["revision"] - 1
            marker = f"Updated {version}." if version >= 0 else "Item 0-0"
            if operation == "setText":
                assert result["applied"] and version == cycle
            elif operation == "listPages":
                assert result["pages"] == [{"pageId": None, "name": "Page 1", "bounded": False}], result
            elif operation == "getTreeSummary":
                assert marker in result["outline"]
            elif operation == "getComputedStyles":
                assert len(result["nodes"]) == 20 and result["nodes"][ids[0]]["box"]
            elif operation == "getWebDocument":
                assert result["document"]["nodes"][text]["text"] == marker
        return cycle, lane, operation, round((sent - due) * 1e6), round((end - due) * 1e6)

    if editor:
        ticks = max(1, int((cycles + 8) * 8 / rate * 60))
        print(design, ticks, sep="\n", file=editor.stdin, flush=True)
        signals.expect("editor ready")

    def finish_editor(revision):
        if editor:
            print(revision, file=editor.stdin, flush=True)
            if editor.wait(timeout=60):
                raise RuntimeError(f"Editor exited with status {editor.returncode}, see the run log")

    if args.writers:
        contended_writes(tool, design, seed["revision"], root, nodes, cycles, 8 / rate if editor else None)
        return finish_editor(seed["revision"] + 8 * (cycles + 8))

    if args.serial:
        out = csv.writer(sys.stdout)
        out.writerow(("cycle", "lane", "tool", "send_lag_us", "scheduled_to_reply_us"))
        for i in range((cycles + 8) * 8):
            row = request(i, time.perf_counter())
            if row[0] >= 8:
                out.writerow(row)
        return

    # The one writer issues edits in order even when it falls behind. Keep
    # the scheduled send times so that backlog still counts towards latency.
    # Readers remain independent. The writers case exercises CAS collisions.
    with ThreadPoolExecutor(max_workers=1) as writer, ThreadPoolExecutor(max_workers=31) as readers:
        start = time.perf_counter()
        jobs = []
        for i in range((cycles + 8) * 8):
            due = start + (i // 8 * 8 if args.burst else i) / rate
            while (remaining := due - time.perf_counter()) > 0:
                time.sleep(min(remaining, 0.001))
            pool = writer if i % 8 == 0 else readers
            jobs.append(pool.submit(request, i, due))
        out = csv.writer(sys.stdout)
        out.writerow(("cycle", "lane", "tool", "send_lag_us", "scheduled_to_reply_us"))
        for job in jobs:
            row = job.result()
            if row[0] >= 8:
                out.writerow(row)
    finish_editor(seed["revision"] + cycles + 8)


def sample_idle(server, path):
    """Measure only the server after all session requests and disconnects complete."""
    start = time.monotonic()
    with open(path, "w", newline="") as output:
        rows = csv.writer(output, lineterminator="\n")
        rows.writerow(("seconds", "rss_kib", "cpu_seconds"))
        for second in range(21):
            time.sleep(max(start + second - time.monotonic(), 0))
            if server.poll() is not None:
                raise RuntimeError(f"Server exited before idle sample {second}")
            rss, cpu = subprocess.check_output(
                ["ps", "-p", str(server.pid), "-o", "rss=", "-o", "time="], text=True
            ).split()
            # MM:SS.cc on macOS and [days-]HH:MM:SS on Linux.
            days, _, clock = cpu.rpartition("-")
            seconds = 0
            for part in clock.split(":"):
                seconds = seconds * 60 + float(part)
            rows.writerow((round(time.monotonic() - start, 3), int(rss),
                           round(int(days or 0) * 86400 + seconds, 3)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--cycles", type=int)
    parser.add_argument("--rate", type=int, default=160)
    parser.add_argument("--compare-builds", action="store_true", help="allow the historical MCP catalog in native benchmark comparisons")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--open-tile", metavar="SHEET_TOOLING", help="click the large design in a rendered Home grid")
    mode.add_argument("--switches", metavar="SHEET_TEST", help="time page and component switches on a large catalog")
    mode.add_argument("--thumbnails", metavar="SHEET_TOOLING", help="time isolated cold library snapshots")
    mode.add_argument("--serial", action="store_true", help="send the same eight lanes in order with only one request in flight")
    mode.add_argument("--sessions", action="store_true", help="open, use and close 16 sessions per wave on four designs")
    mode.add_argument("--motion", metavar="SHEET_TOOLING", help="replay wheel and magnification events in a tooling build")
    mode.add_argument("--screenshots", action="store_true", help="issue batches of eight identical or distinct PNG requests")
    mode.add_argument("--writers", action="store_true", help="race eight writers per cycle, including CAS retries")
    parser.add_argument("--burst", action="store_true", help="issue all eight clients together each cycle at the same average rate")
    parser.add_argument("--frames", type=int, default=24)
    parser.add_argument("--editor-trace", metavar="CSV", help="run the Sheet test binary with the editor open and save frame times")
    parser.add_argument("--idle-trace", metavar="CSV", help="measure the server for 20 seconds after session churn")
    args = parser.parse_args()
    if args.idle_trace and not args.sessions:
        parser.error("--idle-trace needs --sessions")
    if not __debug__:
        parser.error("Run Python without -O to enable response validation")
    if args.cycles is None:
        args.cycles = 10 if args.thumbnails or args.switches or args.open_tile else 200
    if (args.sessions or args.motion or args.thumbnails or args.switches or args.open_tile or args.serial) and (args.burst or args.editor_trace):
        parser.error("session, serial and tooling workloads run on their own")
    if args.screenshots and args.frames < 8:
        parser.error("--screenshots needs at least eight frames")
    if (args.writers and args.burst) or (args.screenshots and (args.burst or args.editor_trace)):
        parser.error("barrier workloads already issue bursts and screenshots need a standalone server")
    if not 1 <= args.frames <= 40 or not math.isfinite(args.rate) or args.rate <= 0 or args.cycles <= 0:
        parser.error("Use 1–40 frames and positive cycles and rate")
    with tempfile.TemporaryDirectory() as data:
        env = dict(os.environ, SHEET_DATA_DIR=data, SHEET_MCP_ADDR="127.0.0.1:0")
        command = [args.binary]
        if args.editor_trace:
            command.extend(["benchmarks::editor_during_mcp", "--exact", "--ignored", "--nocapture"])
            env["SHEET_BENCH_TRACE"] = os.path.abspath(args.editor_trace)
            env["SHEET_BENCH_PARENT"] = data
        with subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                              stderr=subprocess.PIPE, text=True, errors="replace") as server:
            signals = ChildSignals(server.stderr)
            try:
                port = signals.expect("MCP URL")
                print(f"server pid={server.pid}", file=sys.stderr, flush=True)
                design = run(port, args, server if args.editor_trace else None, signals)
                if args.idle_trace:
                    sample_idle(server, args.idle_trace)
                    return  # The child CPU total would also include the ps invocations.
            finally:
                if server.poll() is None:
                    server.terminate()
                    try:
                        server.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        server.kill()
                        server.wait()
                signals.reader.join(timeout=5)
        if args.motion:
            motion(args.motion, data, env, design)
        if args.thumbnails:
            thumbnails(args.thumbnails, data, env, args.cycles)
        if args.open_tile:
            open_tile(args.open_tile, data, env, design, args.cycles)
        if args.switches:
            switches(args.switches, data, env, design, args.cycles)
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    mib = usage.ru_maxrss / (1024 ** 2 if sys.platform == "darwin" else 1024)
    target = "editor + server" if args.editor_trace else "server"
    if args.motion or args.thumbnails or args.open_tile:
        target = "seed server + tooling"
    if args.switches:
        target = "seed server + editor tests"
    print(f"{target} CPU {usage.ru_utime + usage.ru_stime:.3f} s, peak RSS {mib:.1f} MiB", file=sys.stderr)


if __name__ == "__main__":
    main()
