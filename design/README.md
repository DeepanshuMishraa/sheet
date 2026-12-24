# SDLC Flow UI demo (Sheet)

Bản demo UI/UX cho `/sdlc` theo hướng **n8n-style node canvas**, được tạo trong Sheet để chỉnh sửa trực tiếp trước khi triển khai.

## Mở trong Sheet

- Design ID: `design_4d10b40bc663bd613460869fa1d231e8`
- Tên: **SDLC Factory — n8n Flow**
- Trong Sheet: `⌘K` / `Ctrl+K` → dán design ID hoặc tên.

Hoặc dùng **File → Open Design from Git…** và chọn thư mục `design/design_4d10b40bc663bd613460869fa1d231e8`.

## Frames

| Frame | Nội dung |
|---|---|
| `Factory Flow — full pipeline` | `/sdlc` home: 3 trigger (ChatOps, Sentry, Portal), 8 stage, nhánh duplicate/needs human/architecture review/100-turn cap, resource node nối nét đứt (Mimi, LiteLLM, GitLab/MCP), loop cải tiến, inspector Implementer. |
| `Ticket Flow — #42` | Tab Flow của ticket: active path tới Quality, inspector Quality với checks/evidence/events, plan approval là **Open in Mimi** (không nút approve nội bộ). |

## Token

`bg`, `rail`, `canvas`, `panel`, `card`, `line`, `ink`, `muted`, `accent`, `green`, `amber`, `blue`, `purple`, `cyan`, `ui`, `mono` — chỉnh trong Variables panel của Sheet.

## Ảnh xem nhanh

- [Factory Flow](sdlc-factory-flow.png)
- [Ticket Flow](sdlc-ticket-flow.png)

## Ghi chú triển khai

- Canvas là **runtime read-only** ở MVP; không kéo-thả/sửa dây.
- Dùng `@xyflow/react` (MIT) trong Codeably dashboard; n8n chỉ là visual reference (Sustainable Use License).
- Plan approval thuộc authority của Mimi.
- Spec gốc nằm ở repo LiteLLM: `docs/design/SDLC-FLOW-CANVAS.md`, `SDLC-UX-SPEC.md`, `SDLC-API-SPEC.md`, `SDLC-ARCHITECTURE.md`.
