use marginalia::api::{AppState, serve};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

struct ApiBase(String);

#[tauri::command]
fn get_api_base(state: tauri::State<'_, ApiBase>) -> String {
    state.0.clone()
}

#[tauri::command]
async fn pick_notes_folder(app: tauri::AppHandle) -> Option<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |folder| {
        let _ = tx.send(folder.map(|p| p.to_string()));
    });
    rx.await.ok().flatten()
}

/// Boot the embedded loopback Axum API server and run the Tauri desktop window.
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            std::fs::create_dir_all(&data_dir)?;

            let state = AppState::from_data_dir(&data_dir)
                .map_err(|e| std::io::Error::other(e.to_string()))?;

            // Bind synchronously on loopback ephemeral port before the WebView queries get_api_base.
            let std_listener = std::net::TcpListener::bind("127.0.0.1:0")?;
            std_listener.set_nonblocking(true)?;
            let port = std_listener.local_addr()?.port();
            app.manage(ApiBase(format!("http://127.0.0.1:{port}")));

            tauri::async_runtime::spawn(async move {
                if let Ok(listener) = tokio::net::TcpListener::from_std(std_listener) {
                    let _ = serve(listener, state).await;
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![get_api_base, pick_notes_folder])
        .run(tauri::generate_context!())
        .expect("error while running Marginalia desktop app");
}
