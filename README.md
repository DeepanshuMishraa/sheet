<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/images/readme-banner-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/images/readme-banner.png" />
    <img src="./docs/images/readme-banner.png" alt="Sheet's design browser showing a grid of projects" />
  </picture>
</p>

<h1 align="center">Sheet</h1>

<p align="center">
  Design interfaces on an infinite canvas you can edit by hand or with an AI agent.
</p>

<p align="center">
  <a href="https://github.com/DeepanshuMishraa/sheet/releases/latest"><strong>Download Sheet</strong></a>
  ·
  <a href="https://sheet.dipxsy.app">Website</a>
</p>

Sheet is an open-source desktop app for macOS, Windows, and Linux. It saves
your designs locally in SQLite and runs without a Sheet account.
[Run from source](#run-from-source) to try the current native app described below.

## What you can do

- **Lay out screens with CSS.** Arrange frames and reusable components visually.
  Layers are editable web elements, with flexbox and grid for layout.
- **Pick up an existing design.** Bring in Figma layers or `.fig` files, or turn
  HTML into editable layers.
- **Capture a website.** Use [Capture to Sheet](./extensions/browser-capture/README.md)
  in Chrome or ask an agent to run `captureWebsite` with a URL. Edit text,
  boxes and images in the resulting frame.
- **Try the flow.** Use Play to test navigation between frames, hover states, and
  animations on the canvas or in a live browser preview.
- **Review changes on the canvas.** Pin feedback to a layer, assign it to an agent,
  and compare the proposed edits before applying its draft. Version history keeps
  earlier revisions available.
- **Hand off the result.** Export HTML or React with CSS or Tailwind. Save PNG or
  JPG for a quick share, or JSON for the document itself.

## Connect an agent

Open **Settings → Agents** to connect Claude Code, Codex, Cursor, or OpenCode.
For manual setup, use the local MCP endpoint at `http://127.0.0.1:4100/mcp`.

Try asking your agent to create a second version of an open screen in a draft.
You can watch its changes appear as it works, then review and apply the draft
in Sheet. Use **Install skill** in Settings to give your agent the
[Sheet Design Guide](./skills/sheet-design-guide/SKILL.md).

## Run from source

Install Rust with rustup. The repository pins the toolchain.

```sh
cd apps/native
cargo run -p sheet
```

The desktop app starts the local MCP server. See the
[native app guide](./apps/native/README.md) for standalone MCP, testing, and
workspace details.

## License

Sheet is released under the [MIT License](./LICENSE). Bundled third-party
components and assets carry their own licenses.
