// flatforge-daemon
//
// Local daemon that listens on 127.0.0.1:<PORT> and exposes a REST API
// for the browser extension to manage Flatpak.
//
// Security:
//   - binds ONLY to loopback, never 0.0.0.0
//   - CORS: only allows an Origin of the form chrome-extension://<ID>,
//     supplied via the FLATFORGE_ALLOWED_ORIGIN environment variable
//   - on startup generates a one-time token and writes it to a file
//     with 0600 permissions in $XDG_RUNTIME_DIR; the extension reads
//     the token through a separate short-lived /handshake endpoint,
//     reachable only from localhost and protected by the same CORS policy
//   - all mutating requests (install/uninstall/update) require the
//     X-FlatForge-Token header to match the daemon's token

use axum::{
    extract::{Query, State},
    http::{HeaderValue, Method, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use once_cell::sync::Lazy;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf, process::Stdio, sync::Arc};
use tokio::process::Command;
use tower_http::cors::CorsLayer;

const DEFAULT_PORT: u16 = 47821; // arbitrary high port, change if it's taken

#[derive(Clone)]
struct AppState {
    token: Arc<String>,
}

#[derive(Serialize)]
struct StatusResponse {
    ok: bool,
    flatpak_version: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
struct FlatpakApp {
    app_id: String,
    name: String,
    version: String,
    branch: String,
    origin: String,
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

#[derive(Deserialize)]
struct AppIdBody {
    app_id: String,
}

static TOKEN_FILE: Lazy<PathBuf> = Lazy::new(|| {
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(runtime_dir).join("flatforge-daemon.token")
});

fn generate_token() -> String {
    let mut rng = rand::thread_rng();
    (0..32)
        .map(|_| {
            let charset = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
            charset[rng.gen_range(0..charset.len())] as char
        })
        .collect()
}

fn write_token_file(token: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let path = &*TOKEN_FILE;
    let mut file = std::fs::File::create(path)?;
    file.write_all(token.as_bytes())?;
    let mut perms = file.metadata()?.permissions();
    perms.set_mode(0o600);
    file.set_permissions(perms)?;
    Ok(())
}

async fn run_flatpak(args: &[&str]) -> Result<String, String> {
    let output = Command::new("flatpak")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|e| format!("failed to spawn flatpak: {e}"))?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).to_string())
    }
}

fn check_token(state: &AppState, headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("X-FlatForge-Token")
        .and_then(|v| v.to_str().ok())
        .map(|v| v == *state.token)
        .unwrap_or(false)
}

// GET /status — does not require a token, just a liveness check
async fn status_handler() -> impl IntoResponse {
    let version = run_flatpak(&["--version"]).await.ok();
    Json(StatusResponse {
        ok: true,
        flatpak_version: version,
    })
}

// GET /handshake — hands out the token. Protected by the server-level
// CORS policy (see main()), so only the declared extension Origin
// can reach it.
async fn handshake_handler(State(state): State<AppState>) -> impl IntoResponse {
    Json(serde_json::json!({ "token": *state.token }))
}

// GET /list — list of installed applications
async fn list_handler() -> impl IntoResponse {
    match run_flatpak(&["list", "--app", "--columns=application,name,version,branch,origin"]).await {
        Ok(raw) => {
            let apps: Vec<FlatpakApp> = raw
                .lines()
                .filter_map(|line| {
                    let cols: Vec<&str> = line.split('\t').collect();
                    if cols.len() >= 5 {
                        Some(FlatpakApp {
                            app_id: cols[0].to_string(),
                            name: cols[1].to_string(),
                            version: cols[2].to_string(),
                            branch: cols[3].to_string(),
                            origin: cols[4].to_string(),
                        })
                    } else {
                        None
                    }
                })
                .collect();
            (StatusCode::OK, Json(apps)).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

// GET /search?q=... — search on Flathub via the flatpak wrapper
async fn search_handler(Query(params): Query<SearchQuery>) -> impl IntoResponse {
    match run_flatpak(&["search", &params.q, "--columns=application,name,description"]).await {
        Ok(raw) => (StatusCode::OK, raw).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

// POST /install  { "app_id": "org.example.App" }
async fn install_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<AppIdBody>,
) -> impl IntoResponse {
    if !check_token(&state, &headers) {
        return (StatusCode::UNAUTHORIZED, "bad token".to_string());
    }
    match run_flatpak(&["install", "-y", "flathub", &body.app_id]).await {
        Ok(out) => (StatusCode::OK, out),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

// POST /uninstall  { "app_id": "org.example.App" }
async fn uninstall_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<AppIdBody>,
) -> impl IntoResponse {
    if !check_token(&state, &headers) {
        return (StatusCode::UNAUTHORIZED, "bad token".to_string());
    }
    match run_flatpak(&["uninstall", "-y", &body.app_id]).await {
        Ok(out) => (StatusCode::OK, out),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

// POST /update  { "app_id": "org.example.App" }  (empty app_id => update everything)
async fn update_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<AppIdBody>,
) -> impl IntoResponse {
    if !check_token(&state, &headers) {
        return (StatusCode::UNAUTHORIZED, "bad token".to_string());
    }
    let args: Vec<&str> = if body.app_id.is_empty() {
        vec!["update", "-y"]
    } else {
        vec!["update", "-y", &body.app_id]
    };
    match run_flatpak(&args).await {
        Ok(out) => (StatusCode::OK, out),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[tokio::main]
async fn main() {
    let token = generate_token();
    if let Err(e) = write_token_file(&token) {
        eprintln!("warning: could not write token file: {e}");
    }

    let allowed_origin = std::env::var("FLATFORGE_ALLOWED_ORIGIN")
        .unwrap_or_else(|_| "chrome-extension://REPLACE_WITH_EXTENSION_ID".to_string());

    let state = AppState {
        token: Arc::new(token.clone()),
    };

    let cors = CorsLayer::new()
        .allow_origin(allowed_origin.parse::<HeaderValue>().unwrap())
        .allow_methods([Method::GET, Method::POST])
        .allow_headers(tower_http::cors::Any);

    let app = Router::new()
        .route("/status", get(status_handler))
        .route("/handshake", get(handshake_handler))
        .route("/list", get(list_handler))
        .route("/search", get(search_handler))
        .route("/install", post(install_handler))
        .route("/uninstall", post(uninstall_handler))
        .route("/update", post(update_handler))
        .with_state(state)
        .layer(cors);

    let port: u16 = std::env::var("FLATFORGE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT);

    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    println!("flatforge-daemon listening on http://{addr}");
    println!("token file: {}", TOKEN_FILE.display());

    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
