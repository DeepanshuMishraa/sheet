# Play and MCP latency

Run from `apps/native` with the pinned Rust toolchain.

```sh
cargo test --workspace --locked play_and_mcp_latency -- --ignored --nocapture
```

The benchmark opens a loopback server on an ephemeral port with a fresh SQLite database in a temporary directory. It creates four linked screens with 60 cards each over MCP. It opens the signed Play URL, warms the routes and database with eight iterations, then measures 60 iterations. Set `SHEET_BENCH_SAMPLES` to an integer from 10 to 1,000 to change the measured count.

| Metric | Measured interval |
| --- | --- |
| Play shell HTTP | Local TCP connect through receipt of the complete preview shell |
| HTML frame HTTP | Local TCP connect through receipt of the generated HTML frame |
| React frame HTTP | Local TCP connect through receipt of the HTML served to React Play. Bundle transfer is outside this interval. |
| MCP write acknowledgment | Start of a compare-and-swap text edit through its successful MCP response |
| MCP write to SSE event | Start of the edit through receipt of the exact committed revision on an open event stream |
| MCP write to updated HTML | Start of the edit through the revision event and receipt of HTML containing the new text |

Times use a monotonic clock. The server checks for new revisions every 100 ms while the event stream is open. Results report the median, 95th percentile, and maximum in milliseconds. The fixture and timings cover the server, SQLite writes, and loopback transport. Browser startup, React execution, visual rendering, graphics performance, and real-world project sizes need separate measurements.

## Local reference run

Apple M4, 16 GiB RAM, macOS 27.0, Rust 1.99.1. The pinned development server was measured over loopback with the same 1,232-layer fixture, eight warmups, and 60 measured iterations.

| Metric | p50 | p95 | Max |
| --- | ---: | ---: | ---: |
| Play shell HTTP | 2.14 ms | 8.96 ms | 19.05 ms |
| HTML frame HTTP | 3.54 ms | 16.78 ms | 32.53 ms |
| React frame HTTP | 3.76 ms | 8.60 ms | 23.75 ms |
| MCP write acknowledgment | 3.81 ms | 8.13 ms | 12.32 ms |
| MCP write to SSE event | 91.06 ms | 95.13 ms | 105.74 ms |
| MCP write to updated HTML | 94.94 ms | 102.00 ms | 118.85 ms |

The reference run used an independent HTTP client against the built `sheet-mcp` process. The test command above runs the same fixture against the server started in the test process. Sequential edits in this fixture tend to begin soon after the preceding revision check, so event latencies cluster near the 100 ms check interval.

The checked-in benchmark also passed on the same machine. It measured 5.89 ms median and 7.71 ms p95 for the MCP write acknowledgment. Updated HTML arrived in 89.16 ms median and 99.44 ms p95. The slowest updated-HTML sample took 502.69 ms.
