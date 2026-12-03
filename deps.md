# Dependencies (`deps.md`)

All crate versions in `Cargo.toml` are pinned with `=`. Note: `cargo-audit` and `cargo-deny` are not installed in this environment.

## Why `reqwest` replaced `rig`

`rig` 0.47.1 is a fast-moving `0.x` umbrella crate pulling in `rig-agent`, `rig-cli`, `rig-core`, `rig-derive`, `rig-reqwest`, and hundreds of transitive dependencies, with provider-specific typed clients that fight runtime-reconfigurable BYOK settings (switching chat and embedding providers or custom base URLs without restarting) and deterministic mock testing of our strict 5-tool-call SSE loop. Replacing `rig` with `reqwest` (already in `Cargo.toml`) behind a small `LlmClient` trait eliminates those extra transitive crates, gives exact control over SSE streaming, tool-call budgets, and `<untrusted_note>` prompt-injection framing, and makes Milestone 4 integration tests deterministic using a mock provider.

## Pinned Dependencies

### Existing crates (kept from initial `Cargo.toml`)
- **`anyhow = "=1.0.105"`** — Ergonomic error context and propagation across backend services.
- **`axum = "=0.8.9"`** — HTTP router, JSON extractors, and native `axum::response::sse::Sse` streaming bound to `127.0.0.1`.
- **`reqwest = { version = "=0.13.5", features = ["json"] }`** — Outbound HTTP client for OpenAI-compatible and Anthropic streaming chat completions and OpenAI-compatible embeddings.
- **`tokio = { version = "=1.54.1", features = ["full"] }`** — Async runtime driving Axum, `spawn_blocking` SQLite calls, and streaming channels.

### Newly added crates (checked on `docs.rs`)
- **`serde = { version = "=1.0.229", features = ["derive"] }`** — Serialization/deserialization for API payloads, local config (`config.json`), and LLM request/response schemas. Standard foundational Rust crate, actively maintained (`1.0.229` on `crates.io` / `docs.rs`).
- **`serde_json = "=1.0.154"`** — JSON encoding/decoding for config persistence, SSE event payloads, and LLM tool-call arguments. Standard `serde-rs` crate, actively maintained (`docs.rs/serde_json`).
- **`rusqlite = { version = "=0.43.0", features = ["bundled"] }`** — Embedded SQLite driver compiling SQLite from source with FTS5 enabled out of the box via `bundled`, eliminating external system SQLite version skew. Actively maintained (`docs.rs/rusqlite/0.43.0`).
- **`futures-util = "=0.3.34"`** — Provides `Stream` / `StreamExt` combinators for adapting async `reqwest` byte chunks and `mpsc` receivers into Axum SSE streams (already present in the dependency graph via `axum`/`reqwest`). Actively maintained (`docs.rs/futures-util`).
- **`tower-http = { version = "=0.7.1", features = ["fs", "cors"] }`** — Provides `ServeDir` and `ServeFile` (`fs` feature) to serve the built `frontend/dist` SPA from the single Axum binary in production, plus `cors` for local dev flexibility. Actively maintained (`docs.rs/tower-http/0.7.1`).

### Desktop & Mobile Wrapper (`src-tauri/Cargo.toml`) and Android TLS (`Cargo.toml`)
- **`tauri = "=2.13.0"`** — Cross-platform desktop & mobile WebView shell (`wry` / `webkit2gtk` / Android WebView) embedding the Marginalia loopback Axum backend and `frontend/dist` UI into a single native app. Actively maintained (`docs.rs/tauri`).
- **`tauri-plugin-dialog = { version = "=2.8.4", default-features = false, features = ["xdg-portal"] }`** — Native OS folder-picker dialog on desktop (`xdg-portal` on Linux to avoid `gtk-sys` version conflicts with `tauri` 2.13) and native Android document picker (`pick_files`) for importing `.md` notes on Android. Actively maintained (`docs.rs/tauri-plugin-dialog`).
- **`tauri-plugin-fs = "=2.7.1"`** — Official Tauri v2 filesystem plugin (already pulled in by `tauri-plugin-dialog`), used directly via `FsExt` so Rust can read Android SAF `content://` URIs returned by `pick_files` when importing `.md` notes into the local notes directory. Actively maintained (`docs.rs/crate/tauri-plugin-fs/latest`, released 2026-10-14).
- **`tauri-build = "=2.8.0"`** — Compile-time Tauri v2 context/icon/capability generator (`build.rs`). Actively maintained (`docs.rs/tauri-build`).
- **`webpki-root-certs = "=1.0.12"`** (`[target.'cfg(target_os = "android")'.dependencies]` in root `Cargo.toml`) — Compiled-in Mozilla X.509 root CA certificates maintained by the `rustls` team (`docs.rs/webpki-root-certs`, released 2026-11-10). Passed to `reqwest::ClientBuilder::tls_certs_only` on Android so outbound HTTPS calls to LLM/embedding APIs work reliably without Android JNI `rustls-platform-verifier` initialization issues.
