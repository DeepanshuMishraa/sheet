"""Small failure fixtures for the native benchmark drivers. Run with unittest."""

import contextlib
import importlib.util
import io
import os
import sqlite3
import tempfile
import unittest
from pathlib import Path


def load_script(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


driver = load_script("mcp-load")


class CatalogTests(unittest.TestCase):
    def test_warm_home_rejects_missing_empty_and_corrupt_tiles(self):
        with tempfile.TemporaryDirectory() as data:
            root = Path(data)
            with contextlib.closing(sqlite3.connect(root / "sheet.db")) as db:
                db.executescript("""
                    CREATE TABLE design(id TEXT, revision INTEGER);
                    INSERT INTO design VALUES ('demo', 3);
                    CREATE TABLE asset_clock(id INTEGER, stamp INTEGER);
                    INSERT INTO asset_clock VALUES (1, 5);
                """)
            folder = root / "thumbnails"
            folder.mkdir()
            (folder / "demo@2-5.png").touch()
            tile = folder / "demo@3-5.png"
            for payload in (None, b"", b"\x89PNG\r\n\x1a\ntruncated"):
                if payload is not None:
                    tile.write_bytes(payload)
                with self.subTest(payload=payload), self.assertRaisesRegex(RuntimeError, tile.name):
                    driver.warm_thumbnail(root, "demo")


class ChildSignalTests(unittest.TestCase):
    def test_silent_child_has_a_deadline_for_each_handshake(self):
        read, write = os.pipe()
        with os.fdopen(read) as source:
            signals = driver.ChildSignals(source)
            try:
                for signal in ("MCP URL", "editor ready"):
                    with self.assertRaisesRegex(TimeoutError, signal):
                        signals.expect(signal, timeout=0.02)
            finally:
                os.close(write)
                signals.reader.join(timeout=2)
            self.assertFalse(signals.reader.is_alive())

    def test_diagnostics_drain_through_both_handshakes_and_exit(self):
        noise = "slow call\n" * 100_000
        stream = io.StringIO(f"starting\nhttp://127.0.0.1:8123/mcp\neditor ready\n{noise}")
        with contextlib.redirect_stderr(io.StringIO()) as log:
            signals = driver.ChildSignals(stream)
            self.assertEqual(signals.expect("MCP URL", timeout=2), 8123)
            signals.expect("editor ready", timeout=2)
            signals.reader.join(timeout=2)
            self.assertFalse(signals.reader.is_alive())
            self.assertEqual(log.getvalue(), "starting\n" + noise)
            with self.assertRaisesRegex(RuntimeError, "end of stderr"):
                signals.expect("editor ready", timeout=2)


if __name__ == "__main__":
    unittest.main()
