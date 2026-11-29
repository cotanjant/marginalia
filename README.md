# Marginalia

Local-first Markdown notes viewer with a read-only RAG research agent.

- **Backend:** Rust + Axum + SQLite FTS5 (`rusqlite` bundled) + `reqwest` (bound strictly to `127.0.0.1`)
- **Frontend:** Vite + React + TypeScript served by the Axum binary
- **Security:** Notes folder is read-only; path traversal and symlink escapes are rejected; note contents are wrapped as `<untrusted_note>` data; BYOK API keys are stored only in `data/config.json` (`0600`) and never sent to the browser.

## Run

Build the frontend once (for Milestone 5 UI), then start the backend with one command:

```bash
cargo run
```

Server listens on `http://127.0.0.1:3000`. Optional environment variables:
- `MARGINALIA_PORT` (default `3000`)
- `MARGINALIA_DATA_DIR` (default `./data`)

## Configure via API (or Settings UI)

Chat and embedding providers are configured independently:

```bash
curl -X PUT http://127.0.0.1:3000/api/settings \
  -H 'Content-Type: application/json' \
  -d '{
    "notes_dir": "/path/to/your/markdown/notes",
    "chat": {
      "provider": "openai_compatible",
      "base_url": "https://api.openai.com/v1",
      "model": "gpt-4o-mini",
      "api_key": "YOUR_CHAT_KEY"
    },
    "embedding": {
      "provider": "none",
      "base_url": "https://api.openai.com/v1",
      "model": "text-embedding-3-small"
    }
  }'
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
