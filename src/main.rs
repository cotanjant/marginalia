use anyhow::Result;
use marginalia::api::{AppState, build_router};
use std::net::SocketAddr;
use std::path::PathBuf;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<()> {
    let data_dir = std::env::var("MARGINALIA_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("./data"));
    let port: u16 = std::env::var("MARGINALIA_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);

    let state = AppState::from_data_dir(data_dir)?;
    let app = build_router(state);

    // Bind strictly to loopback 127.0.0.1.
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = TcpListener::bind(addr).await?;
    println!("Marginalia listening on http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}
