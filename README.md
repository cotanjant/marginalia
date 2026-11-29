# Marginalia

[![Release Marginalia](https://github.com/cotanjant/marginalia/actions/workflows/release.yml/badge.svg)](https://github.com/cotanjant/marginalia/actions/workflows/release.yml)

Local-first Markdown notes viewer & editor with a cited, read-only RAG research agent.

- **Desktop App:** Tauri v2 (`src-tauri/`) packaging the UI and loopback server into a single native executable/installer with an OS folder picker
- **Backend:** Rust + Axum + SQLite FTS5 (`rusqlite` bundled) + `reqwest` (bound strictly to `127.0.0.1`)
- **Frontend:** Vite + React + TypeScript served from the Rust binary
- **Security:** Notes remain plain `.md` files on disk; path traversal and symlink escapes are rejected on both reads and UI writes; the AI agent has read-only tools (`search_notes`, `read_note`) with `<untrusted_note>` framing; BYOK API keys are stored only locally (`0600`) and never exposed to the browser.

## Run (Web / CLI)

Build the frontend once, then start the backend with one command:

```bash
cd frontend && npm install && npm run build && cd ..
cargo run
```

Open `http://127.0.0.1:3000`. Optional environment variables:
- `MARGINALIA_PORT` (default `3000`)
- `MARGINALIA_DATA_DIR` (default `./data`)

## Desktop App (Tauri v2)

Run in development mode (hot-reloading UI + native window) from the repository root:

```bash
./frontend/node_modules/.bin/tauri dev
```

Build a release desktop binary / installer locally from the repository root:

```bash
./frontend/node_modules/.bin/tauri build
```

## Automated Releases & Version Bumping

Pushing to `main` (or manually triggering the **Release Marginalia** workflow in GitHub Actions) automatically:
1. Calculates the next SemVer version from `v*.*.*` git tags and commits via `scripts/bump-version.mjs` (`auto`, `patch`, `minor`, or `major`).
2. Updates `Cargo.toml`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, and `frontend/package.json` in sync and tags `v<version>`.
3. Builds cross-platform Tauri v2 single executables / installers (Linux AppImage + `.deb`, macOS Apple Silicon + Intel `.dmg`, Windows `.exe` + `.msi`) and publishes them to the **GitHub Releases** page.

You can preview the next auto-detected version locally with:

```bash
node scripts/bump-version.mjs --next auto --dry-run
```

## Streaming Chat (`POST /api/chat` over SSE)

```bash
curl -N -X POST http://127.0.0.1:3000/api/chat \
  -H 'Content-Type: application/json' \
  -d '{"question": "How does pinning work in my Rust notes?"}'
```

Streamed SSE events:
- `event: tool_call` — tool name, arguments, and `call_index` / `max_calls` (`5`)
- `event: tool_result` — tool execution summary and discovered `[note § heading]` citations
- `event: delta` — streamed assistant text tokens
- `event: citations` — deduplicated citations list
- `event: done` — total tool calls used
- `event: error` — error message if provider or configuration fails
