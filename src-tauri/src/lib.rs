use marginalia::api::{AppState, serve};
use marginalia::notes;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::Manager;
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_fs::FsExt;

struct ApiBase(String);
struct DefaultNotesDir(PathBuf);

#[derive(Debug, Serialize)]
struct ImportNotesResult {
    imported: Vec<String>,
    skipped: usize,
}

#[tauri::command]
fn get_api_base(state: tauri::State<'_, ApiBase>) -> String {
    state.0.clone()
}

#[tauri::command]
fn get_platform() -> &'static str {
    #[cfg(target_os = "android")]
    {
        "android"
    }
    #[cfg(target_os = "ios")]
    {
        "ios"
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        "desktop"
    }
}

#[tauri::command]
fn get_default_notes_dir(state: tauri::State<'_, DefaultNotesDir>) -> Result<String, String> {
    std::fs::create_dir_all(&state.0).map_err(|e| e.to_string())?;
    Ok(state.0.to_string_lossy().to_string())
}

#[tauri::command]
async fn pick_notes_folder(app: tauri::AppHandle) -> Option<String> {
    #[cfg(desktop)]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.dialog().file().pick_folder(move |folder| {
            let _ = tx.send(folder.map(|p| p.to_string()));
        });
        rx.await.ok().flatten()
    }
    #[cfg(mobile)]
    {
        let _ = app;
        None
    }
}

/// Turn an arbitrary picked filename or content URI segment into a safe `.md` note ID.
fn sanitize_imported_note_name(raw_name: &str, fallback_index: usize) -> String {
    let decoded = raw_name
        .rsplit(['/', '\\', ':'])
        .next()
        .unwrap_or("")
        .trim();

    let stem_raw = decoded
        .strip_suffix(".md")
        .or_else(|| decoded.strip_suffix(".MD"))
        .or_else(|| decoded.strip_suffix(".markdown"))
        .or_else(|| decoded.strip_suffix(".txt"))
        .unwrap_or(decoded);

    let mut clean = String::with_capacity(stem_raw.len());
    for ch in stem_raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ' ') {
            clean.push(ch);
        } else if ch == '.' && !clean.is_empty() {
            clean.push('-');
        }
    }

    let trimmed = clean.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        format!("imported-note-{fallback_index}.md")
    } else {
        format!("{trimmed}.md")
    }
}

fn derive_name_from_file_path(file_path: &FilePath, fallback_index: usize) -> String {
    match file_path {
        FilePath::Path(p) => p
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| sanitize_imported_note_name(s, fallback_index))
            .unwrap_or_else(|| format!("imported-note-{fallback_index}.md")),
        FilePath::Url(url) => {
            let last_seg = url
                .path_segments()
                .and_then(|mut segs| segs.next_back())
                .unwrap_or("");
            // Simple percent-decoding for common `%20`, `%2F`, `%3A` in Android content URIs.
            let decoded = percent_decode_basic(last_seg);
            sanitize_imported_note_name(&decoded, fallback_index)
        }
    }
}

fn percent_decode_basic(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn create_unique_note(root: &Path, preferred_id: &str, content: &str) -> Result<String, String> {
    match notes::create_note(root, preferred_id, content) {
        Ok(doc) => return Ok(doc.id),
        Err(notes::NoteError::AlreadyExists(_)) => {}
        Err(err) => return Err(err.to_string()),
    }

    let base = preferred_id.strip_suffix(".md").unwrap_or(preferred_id);
    for suffix in 2..=999 {
        let candidate = format!("{base}-{suffix}.md");
        match notes::create_note(root, &candidate, content) {
            Ok(doc) => return Ok(doc.id),
            Err(notes::NoteError::AlreadyExists(_)) => continue,
            Err(err) => return Err(err.to_string()),
        }
    }
    Err(format!("could not allocate unique filename for {preferred_id}"))
}

#[tauri::command]
async fn import_markdown_files(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    default_dir: tauri::State<'_, DefaultNotesDir>,
) -> Result<ImportNotesResult, String> {
    let notes_dir = {
        let current = state.settings.read().await.notes_dir.clone();
        match current {
            Some(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
            _ => {
                std::fs::create_dir_all(&default_dir.0).map_err(|e| e.to_string())?;
                let dir_str = default_dir.0.to_string_lossy().to_string();
                let mut guard = state.settings.write().await;
                guard.notes_dir = Some(dir_str);
                state
                    .settings_store
                    .save(&guard)
                    .map_err(|e| e.to_string())?;
                default_dir.0.clone()
            }
        }
    };

    let (tx, rx) = tokio::sync::oneshot::channel();
    let dialog = app.dialog().file();
    #[cfg(desktop)]
    let dialog = dialog.add_filter("Markdown", &["md", "markdown"]);
    dialog.pick_files(move |files| {
        let _ = tx.send(files);
    });

    let Some(picked) = rx.await.ok().flatten() else {
        return Ok(ImportNotesResult {
            imported: Vec::new(),
            skipped: 0,
        });
    };

    let mut imported = Vec::new();
    let mut skipped = 0usize;

    for (idx, file_path) in picked.into_iter().enumerate() {
        let Ok(content) = app.fs().read_to_string(file_path.clone()) else {
            skipped += 1;
            continue;
        };
        let preferred_id = derive_name_from_file_path(&file_path, idx + 1);
        let root_clone = notes_dir.clone();
        let created = tokio::task::spawn_blocking(move || {
            create_unique_note(&root_clone, &preferred_id, &content)
        })
        .await
        .map_err(|e| e.to_string())?;

        match created {
            Ok(id) => imported.push(id),
            Err(_) => skipped += 1,
        }
    }

    if !imported.is_empty() {
        let index = state.index.clone();
        let root_for_index = notes_dir.clone();
        let _ = tokio::task::spawn_blocking(move || index.reindex_notes(&root_for_index, None)).await;
    }

    Ok(ImportNotesResult { imported, skipped })
}

/// Boot the embedded loopback Axum API server and run the Tauri desktop/mobile shell.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            std::fs::create_dir_all(&data_dir)?;

            let default_notes_dir = data_dir.join("notes");
            let state = AppState::from_data_dir(&data_dir)
                .map_err(|e| std::io::Error::other(e.to_string()))?;

            // On mobile platforms (Android/iOS), scoped storage does not offer a desktop
            // folder picker, so provision a persistent plain-.md notes folder on first launch.
            #[cfg(mobile)]
            {
                std::fs::create_dir_all(&default_notes_dir)?;
                let mut guard = state.settings.blocking_write();
                if guard.notes_dir.is_none() {
                    guard.notes_dir = Some(default_notes_dir.to_string_lossy().to_string());
                    state
                        .settings_store
                        .save(&guard)
                        .map_err(|e| std::io::Error::other(e.to_string()))?;
                    let _ = state.index.reindex_notes(&default_notes_dir, None);
                }
            }

            // Bind synchronously on loopback ephemeral port before the WebView queries get_api_base.
            let std_listener = std::net::TcpListener::bind("127.0.0.1:0")?;
            std_listener.set_nonblocking(true)?;
            let port = std_listener.local_addr()?.port();
            app.manage(ApiBase(format!("http://127.0.0.1:{port}")));
            app.manage(DefaultNotesDir(default_notes_dir));
            app.manage(state.clone());

            tauri::async_runtime::spawn(async move {
                if let Ok(listener) = tokio::net::TcpListener::from_std(std_listener) {
                    let _ = serve(listener, state).await;
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_api_base,
            get_platform,
            get_default_notes_dir,
            pick_notes_folder,
            import_markdown_files
        ])
        .run(tauri::generate_context!())
        .expect("error while running Marginalia app");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_imported_filenames_and_blocks_traversal() {
        assert_eq!(sanitize_imported_note_name("my note.md", 1), "my note.md");
        assert_eq!(
            sanitize_imported_note_name("primary:Documents/../../evil.md", 1),
            "evil.md"
        );
        assert_eq!(
            sanitize_imported_note_name(".hidden.md", 2),
            "hidden.md"
        );
        assert_eq!(
            sanitize_imported_note_name("...", 3),
            "imported-note-3.md"
        );
        assert_eq!(
            percent_decode_basic("primary%3ADocuments%2FMeeting%20Notes.md"),
            "primary:Documents/Meeting Notes.md"
        );
    }
}
