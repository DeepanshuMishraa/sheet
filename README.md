<p align="center">
  <img src="./readme-banner.png" alt="Sheet" />
</p>

<h1 align="center">Sheet</h1>

<p align="center">
  A local-first infinite canvas for UI design — one your agent can edit.
</p>

Arrange structured UI nodes on a canvas. Connect Claude, Codex, Cursor, or
opencode over MCP and they mutate the same document through typed transactions.

- **Agent-native** — 34 MCP tools over the same engine the editor uses
- **Local-first** — one SQLite file, one loopback server, no accounts
- **Versioned** — history, plus isolated drafts you can merge back
- **One-way export** — HTML, JSON, PNG, JPG

## Quick start

Needs Rust (the toolchain is pinned in `apps/native/rust-toolchain.toml`).

```bash
cd apps/native
cargo run -p sheet                                  # the app; starts the MCP server on 127.0.0.1:4100
cargo run -p sheet-server --bin sheet-mcp           # the MCP server alone
cargo run -p sheet-server --bin sheet-mcp -- --stdio  # MCP over stdio
cargo build --release -p sheet -p sheet-server      # release binaries
cargo test --workspace                              # every crate's tests
```

Point an MCP client at `http://127.0.0.1:4100/mcp`. Settings › Agents in the
app writes the config for Claude Code, Codex, Cursor, opencode and others.

## Design guide skill

Teaches an agent to use the canvas tools well. Add `-g` to install globally.

```bash
npx skills add https://github.com/DeepanshuMishraa/sheet/tree/main/skills/sheet-design-guide
```

## Layout

| Path | Role |
|------|------|
| `apps/native/apps/sheet` | The Rune app: design browser, editor, settings |
| `apps/native/crates/sheet-model` | Web document, typed transactions with inverses, merge, export |
| `apps/native/crates/sheet-css` | CSS values, selectors, cascade, computed styles |
| `apps/native/crates/sheet-layout` | CSS layout on Taffy, inline text |
| `apps/native/crates/sheet-render` | Painting, thumbnails, offscreen PNG/JPG captures |
| `apps/native/crates/sheet-db` | SQLite schema, designs, branches, versions, comments, assets |
| `apps/native/crates/sheet-server` | MCP (HTTP and stdio), presence, assets, hand-off links |
| `apps/native/crates/sheet-icons` | Hugeicons and Lucide |
| `apps/native/crates/sheet-shaders` | Paper shaders on the GPU |
| `apps/native/crates/sheet-setup` | Agent config installer |
| `apps/site` | The website |

See [AGENTS.md](./AGENTS.md) and [apps/native/README.md](./apps/native/README.md).

**Stack:** Rust · [Rune](https://github.com/anomalyco/rune) · Taffy · wgpu · SQLite

## Credits

Sheet began as a fork of [lassejlv/loora](https://github.com/lassejlv/loora),
the canvas design tool for agents created by [Lasse (@lassejlv)](https://github.com/lassejlv).
It has since diverged into a local-first desktop app with its own history, but
the original idea and foundation are theirs. Thank you.

## License

[AGPL-3.0-or-later](./LICENSE). Original work © Lasse ([lassejlv/loora](https://github.com/lassejlv/loora));
modifications © 2026 Deepanshu Mishra. Fork, modify, and self-host freely; if
you offer a modified version over a network, you must share its source under the
same license.
