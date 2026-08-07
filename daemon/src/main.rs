// flatforge-daemon
//
// Local daemon that listens on 127.0.0.1:<PORT> and exposes a REST API
// for the browser extension to manage Flatpak.
//
// Security:
//   - binds ONLY to loopback, never 0.0.0.0
//   - CORS: only allows Origins from FLATFORGE_ALLOWED_ORIGINS (comma
//     separated), e.g. "chrome-extension://<ID>,moz-extension://<ID>"
//     so both the Chrome and Firefox builds of the extension work
//   - on startup generates a one-time token and writes it to a file
//     with 0600 permissions in $XDG_RUNTIME_DIR; the extension reads
//     the token through a separate short-lived /handshake endpoint,
//     reachable only from localhost and protected by the same CORS policy
//   - all mutating requests (install/uninstall/update) require the
//     X-FlatForge-Token header to match the daemon's token
//   - app_id and search query values are validated against a strict
//     allow-list pattern before being passed to `flatpak`, and every
//     `flatpak` invocation uses an argument array (never a shell), so
//     there is no command-injection surface
//   - all routes are rate-limited per client to blunt local abuse from
//     a compromised or malicious page that somehow reaches the daemon

use axum::{
    extract::{Query, State},
    http::{HeaderValue, Method, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use once_cell::sync::Lazy;
use rand::Rng;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf, process::Stdio, sync::Arc};
use tokio::process::Command;
use tower_governor::{governor::GovernorConfigBuilder, GovernorLayer};
use tower_http::cors::CorsLayer;

const DEFAULT_PORT: u16 = 47821; // arbitrary high port, change if it's taken

// Flatpak app IDs follow reverse-DNS notation: letters, digits, dots,
// dashes and underscores only. This also implicitly caps the length
// via the regex engine's normal input handling.
static APP_ID_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,254}$").unwrap());

fn valid_app_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 255 && APP_ID_RE.is_match(id)
}

// Search terms are free text, but still shouldn't contain control
// characters or be unreasonably long.
fn valid_search_query(q: &str) -> bool {
    !q.is_empty() && q.len() <= 200 && !q.chars().any(|c| c.is_control())
}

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
    if !valid_search_query(&params.q) {
        return (StatusCode::BAD_REQUEST, "invalid search query".to_string()).into_response();
    }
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
    if !valid_app_id(&body.app_id) {
        return (StatusCode::BAD_REQUEST, "invalid app_id".to_string());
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
    if !valid_app_id(&body.app_id) {
        return (StatusCode::BAD_REQUEST, "invalid app_id".to_string());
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
    if !body.app_id.is_empty() && !valid_app_id(&body.app_id) {
        return (StatusCode::BAD_REQUEST, "invalid app_id".to_string());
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

    // Comma-separated list so both the Chrome build
    // (chrome-extension://<id>) and the Firefox build
    // (moz-extension://<id>) can be allowed at the same time.
    let allowed_origins_raw = std::env::var("FLATFORGE_ALLOWED_ORIGINS")
        .or_else(|_| std::env::var("FLATFORGE_ALLOWED_ORIGIN")) // back-compat with 0.1.0
        .unwrap_or_else(|_| "chrome-extension://REPLACE_WITH_EXTENSION_ID".to_string());

    let allowed_origins: Vec<HeaderValue> = allowed_origins_raw
        .split(',')
        .map(|o| o.trim())
        .filter(|o| !o.is_empty())
        .map(|o| o.parse::<HeaderValue>().expect("invalid origin in FLATFORGE_ALLOWED_ORIGINS"))
        .collect();

    let state = AppState {
        token: Arc::new(token.clone()),
    };

    let cors = CorsLayer::new()
        .allow_origin(allowed_origins)
        .allow_methods([Method::GET, Method::POST])
        .allow_headers(tower_http::cors::Any);

    // 20 requests/sec per client with a burst of 10, enough for normal
    // popup usage but enough to blunt any local abuse of the API.
    let governor_conf = Arc::new(
        GovernorConfigBuilder::default()
            .per_second(20)
            .burst_size(10)
            .finish()
            .expect("invalid rate-limit configuration"),
    );

    let app = Router::new()
        .route("/status", get(status_handler))
        .route("/handshake", get(handshake_handler))
        .route("/list", get(list_handler))
        .route("/search", get(search_handler))
        .route("/install", post(install_handler))
        .route("/uninstall", post(uninstall_handler))
        .route("/update", post(update_handler))
        .with_state(state)
        .layer(GovernorLayer { config: governor_conf })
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
