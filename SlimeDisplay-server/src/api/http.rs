//! Axum routes for the control API (README §6.1).

use axum::{
    extract::State,
    http::{header, header::AUTHORIZATION, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::AppState;
use crate::{
    display::{DisplayConfig, DisplayError, DisplayInfo, DisplayStatus},
    security::AuthError,
    webrtc::SessionSummary,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(index))
        .route("/detailed", get(detailed_index))
        .route("/client", get(|| async { Redirect::permanent("/client/") }))
        .route("/client/", get(client_index))
        .route(
            "/client/detailed",
            get(|| async { Redirect::permanent("/client/detailed/") }),
        )
        .route("/client/detailed/", get(client_detailed_index))
        .route("/client/detailed/app.js", get(client_js))
        .route("/client/detailed/styles.css", get(client_css))
        .route("/client/app.js", get(client_js))
        .route("/client/styles.css", get(client_css))
        .route("/api/health", get(health))
        .route("/api/device", get(device))
        .route(
            "/api/display",
            get(get_display)
                .post(create_display)
                .delete(destroy_display),
        )
        .route("/api/stream/start", post(start_stream))
        .route("/api/stream/stop", post(stop_stream))
        .route("/api/sessions", get(list_sessions))
        .route("/api/vdd", get(get_vdd))
        .route("/api/vdd/enable", post(enable_vdd))
        .route("/api/vdd/disable", post(disable_vdd))
        .route("/api/vdd/restart", post(restart_vdd))
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../../frontend/simple.html"))
}

async fn detailed_index() -> Html<&'static str> {
    Html(include_str!("../../frontend/test.html"))
}

async fn client_index() -> Html<&'static str> {
    Html(include_str!("../../../SlimeDisplay-client/web-test/simple.html"))
}

async fn client_detailed_index() -> Html<&'static str> {
    Html(include_str!("../../../SlimeDisplay-client/web-test/index.html"))
}

async fn client_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        include_str!("../../../SlimeDisplay-client/web-test/app.js"),
    )
}

async fn client_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../../../SlimeDisplay-client/web-test/styles.css"),
    )
}

#[derive(Debug)]
pub enum ApiError {
    Unauthorized,
    Forbidden(String),
    Conflict(String),
    NotImplemented(String),
    Internal(String),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized".to_owned()),
            ApiError::Forbidden(message) => (StatusCode::FORBIDDEN, message),
            ApiError::Conflict(message) => (StatusCode::CONFLICT, message),
            ApiError::NotImplemented(message) => (StatusCode::NOT_IMPLEMENTED, message),
            ApiError::Internal(message) => (StatusCode::INTERNAL_SERVER_ERROR, message),
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

impl From<DisplayError> for ApiError {
    fn from(e: DisplayError) -> Self {
        match &e {
            DisplayError::InvalidState { .. } => ApiError::Conflict(e.to_string()),
            DisplayError::Native(_) => ApiError::Internal(e.to_string()),
        }
    }
}

impl From<AuthError> for ApiError {
    fn from(_: AuthError) -> Self {
        ApiError::Unauthorized
    }
}

fn authorize(state: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    let header = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
    state.auth.verify_bearer(header)?;
    Ok(())
}

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}

#[derive(Serialize)]
struct DeviceResponse {
    name: String,
    server_id: Uuid,
    protocol_version: &'static str,
    library_version: Option<u32>,
    lan_ip: Option<String>,
    http_port: u16,
}

fn detect_lan_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let addr = socket.local_addr().ok()?;
    if addr.ip().is_loopback() {
        None
    } else {
        Some(addr.ip().to_string())
    }
}

async fn device(State(state): State<AppState>) -> Json<DeviceResponse> {
    let library_version = state.display.lock().await.library_version();
    let lan_ip = if state.config.http_addr.ip().is_unspecified() {
        detect_lan_ip()
    } else {
        Some(state.config.http_addr.ip().to_string())
    };
    Json(DeviceResponse {
        name: state.config.device_name.clone(),
        server_id: state.auth.server_id(),
        protocol_version: crate::PROTOCOL_VERSION,
        library_version,
        lan_ip,
        http_port: state.config.http_addr.port(),
    })
}

async fn get_display(State(state): State<AppState>) -> Json<DisplayStatus> {
    Json(state.display.lock().await.status())
}

// TODO: native calls block; move them to spawn_blocking if they turn out to be slow.
async fn create_display(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(config): Json<DisplayConfig>,
) -> Result<Json<DisplayInfo>, ApiError> {
    authorize(&state, &headers)?;
    let info = state.display.lock().await.create_display(config)?;
    state.streams.reset();
    Ok(Json(info))
}

async fn destroy_display(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    authorize(&state, &headers)?;
    state.display.lock().await.destroy_display()?;
    Ok(StatusCode::NO_CONTENT)
}

async fn start_stream(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    authorize(&state, &headers)?;
    let sink = state.streams.frame_sink();
    state.display.lock().await.start_stream(sink)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stop_stream(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    authorize(&state, &headers)?;
    state.display.lock().await.stop_stream()?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<SessionSummary>>, ApiError> {
    authorize(&state, &headers)?;
    Ok(Json(state.peers.list_sessions().await))
}

#[cfg(windows)]
#[derive(Serialize)]
struct VddResponse {
    supported: bool,
    installed: bool,
    device: Option<crate::display::vdd::VddDeviceInfo>,
    modes: Vec<crate::display::vdd::VddDisplayMode>,
    error: Option<String>,
}

#[cfg(not(windows))]
#[derive(Serialize)]
struct VddResponse {
    supported: bool,
    installed: bool,
    device: Option<Value>,
    modes: Vec<Value>,
    error: Option<String>,
}

#[cfg(windows)]
fn query_windows_vdd_state() -> VddResponse {
    use crate::display::vdd::{VddError, VddManager};

    let manager = VddManager::new();
    match manager.status() {
        Ok(device) => {
            let modes = if device.is_enabled {
                manager.supported_modes().unwrap_or_default()
            } else {
                Vec::new()
            };
            VddResponse {
                supported: true,
                installed: true,
                device: Some(device),
                modes,
                error: None,
            }
        }
        Err(VddError::NotInstalled) => VddResponse {
            supported: true,
            installed: false,
            device: None,
            modes: Vec::new(),
            error: None,
        },
        Err(err) => VddResponse {
            supported: true,
            installed: false,
            device: None,
            modes: Vec::new(),
            error: Some(err.to_string()),
        },
    }
}

#[cfg(windows)]
fn map_vdd_error(err: crate::display::vdd::VddError) -> ApiError {
    use crate::display::vdd::VddError;
    match err {
        VddError::PermissionDenied => ApiError::Forbidden(err.to_string()),
        VddError::NotInstalled | VddError::RebootRequired => ApiError::Conflict(err.to_string()),
        _ => ApiError::Internal(err.to_string()),
    }
}

async fn get_vdd() -> Result<Json<VddResponse>, ApiError> {
    #[cfg(windows)]
    {
        let response = tokio::task::spawn_blocking(query_windows_vdd_state)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        Ok(Json(response))
    }
    #[cfg(not(windows))]
    {
        Ok(Json(VddResponse {
            supported: false,
            installed: false,
            device: None,
            modes: Vec::new(),
            error: None,
        }))
    }
}

#[cfg(windows)]
#[derive(Clone, Copy)]
enum VddAction {
    Enable,
    Disable,
    Restart,
}

async fn run_vdd_action(
    state: AppState,
    headers: HeaderMap,
    #[cfg(windows)] action: VddAction,
) -> Result<Json<VddResponse>, ApiError> {
    authorize(&state, &headers)?;
    #[cfg(windows)]
    {
        let response = tokio::task::spawn_blocking(move || {
            let manager = crate::display::vdd::VddManager::new();
            let result = match action {
                VddAction::Enable => manager.enable(),
                VddAction::Disable => manager.disable(),
                VddAction::Restart => manager.restart(),
            };
            result.map_err(map_vdd_error)?;
            Ok::<_, ApiError>(query_windows_vdd_state())
        })
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))??;
        Ok(Json(response))
    }
    #[cfg(not(windows))]
    {
        Err(ApiError::NotImplemented(
            "VDD control is only supported on Windows".to_owned(),
        ))
    }
}

async fn enable_vdd(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<VddResponse>, ApiError> {
    run_vdd_action(
        state,
        headers,
        #[cfg(windows)]
        VddAction::Enable,
    )
    .await
}

async fn disable_vdd(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<VddResponse>, ApiError> {
    run_vdd_action(
        state,
        headers,
        #[cfg(windows)]
        VddAction::Disable,
    )
    .await
}

async fn restart_vdd(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<VddResponse>, ApiError> {
    run_vdd_action(
        state,
        headers,
        #[cfg(windows)]
        VddAction::Restart,
    )
    .await
}
