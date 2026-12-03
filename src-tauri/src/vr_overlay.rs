//! The standalone VR overlay window.
//!
//! The overlay is intentionally independent from the remote WebView: it owns
//! its own local page, talks to the dsh-remote-control WebSocket directly and
//! uses the remote quick-question HTTP endpoints for speech and image uploads.
//! It must never inject anything into the remote page.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::webview::PermissionResponse;
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::{HeaderValue, USER_AGENT};
use tokio_tungstenite::tungstenite::Message;

use crate::capture;
use crate::logging;
use crate::paths;
use crate::settings::{self, Settings};
use crate::state::AppState;

pub const WINDOW_LABEL: &str = "vr-overlay";

const STATUS_EVENT: &str = "vr-overlay-status";
const SETTINGS_EVENT: &str = "vr-overlay-settings";
const SETTING_EVENT: &str = "vr-overlay-setting";
const THEME_EVENT: &str = "vr-overlay-theme";
const ACCENT_EVENT: &str = "vr-overlay-accent";

const OVERLAY_WIDTH: f64 = 340.0;
const OVERLAY_HEIGHT: f64 = 500.0;
/// Keep the overlay away from the work-area edges.
const OVERLAY_MARGIN: f64 = 32.0;
const MAX_QUESTION_CHARS: usize = 4000;
const MAX_AUDIO_BYTES: usize = 8 * 1024 * 1024;
const MAX_AVATAR_BYTES: usize = 8 * 1024 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const WS_HEARTBEAT: Duration = Duration::from_secs(30);
const WS_STALE_AFTER: Duration = Duration::from_secs(70);

/// The remote page identifies the standalone overlay by this marker instead of
/// the browser User-Agent used by the main remote WebView.
fn overlay_user_agent() -> String {
    format!("RC-Companion VROverlay/{}", env!("CARGO_PKG_VERSION"))
}

#[derive(Debug, Clone, Serialize)]
pub struct OverlayError {
    pub code: String,
    pub message: String,
}

impl OverlayError {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for OverlayError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct OverlayStatus {
    pub connected: bool,
    pub connecting: bool,
    pub voice_ready: bool,
    pub allow_images: bool,
    pub phase: String,
    pub question: String,
    pub answer: String,
    pub error: String,
    pub error_code: String,
    pub empty: bool,
    pub stopped: bool,
    pub pending: bool,
    pub session_id: Option<String>,
    pub workspace_id: Option<String>,
    pub updated_at: u64,
}

impl Default for OverlayStatus {
    fn default() -> Self {
        Self {
            connected: false,
            connecting: false,
            voice_ready: false,
            allow_images: false,
            phase: "idle".to_string(),
            question: String::new(),
            answer: String::new(),
            error: String::new(),
            error_code: String::new(),
            empty: false,
            stopped: false,
            pending: false,
            session_id: None,
            workspace_id: None,
            updated_at: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct OverlayBootstrap {
    pub language: String,
    pub theme: String,
    pub reduce_motion: bool,
    pub microphone_label: String,
    pub delay_vr_capture: bool,
    pub wake_word: String,
    pub wake_tokens: String,
    pub avatar: String,
    pub accent: String,
    pub status: OverlayStatus,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverlayCapture {
    pub image_id: String,
    pub thumbnail: String,
    pub preview: String,
    pub preview_width: u32,
    pub preview_height: u32,
}

#[derive(Debug, Clone, Serialize)]
struct OverlaySettingsPayload {
    language: String,
    reduce_motion: bool,
    microphone_label: String,
    delay_vr_capture: bool,
    wake_word: String,
    wake_tokens: String,
    avatar: String,
}

#[derive(Default)]
struct Connection {
    key: String,
    sender: Option<mpsc::UnboundedSender<String>>,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
}

pub struct VrOverlay {
    status: Mutex<OverlayStatus>,
    theme: Mutex<String>,
    accent: Mutex<String>,
    collapsed: Mutex<bool>,
    connection: Mutex<Connection>,
    sync_lock: Mutex<()>,
    wake: crate::wake::WakeRuntime,
}

impl Default for VrOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl VrOverlay {
    pub fn new() -> Self {
        Self {
            status: Mutex::new(OverlayStatus::default()),
            theme: Mutex::new("dark".to_string()),
            accent: Mutex::new(String::new()),
            collapsed: Mutex::new(false),
            connection: Mutex::new(Connection::default()),
            sync_lock: Mutex::new(()),
            wake: crate::wake::WakeRuntime::new(),
        }
    }

    fn status(&self) -> OverlayStatus {
        self.status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn theme(&self) -> String {
        self.theme
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn accent(&self) -> String {
        self.accent
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn update(&self, app: &AppHandle, apply: impl FnOnce(&mut OverlayStatus)) -> OverlayStatus {
        let snapshot = {
            let mut status = self
                .status
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            apply(&mut status);
            status.updated_at = now_millis();
            status.clone()
        };
        let _ = app.emit(STATUS_EVENT, &snapshot);
        snapshot
    }

    fn send_text(&self, text: String) -> bool {
        let sender = self
            .connection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .sender
            .clone();
        sender
            .map(|sender| sender.send(text).is_ok())
            .unwrap_or(false)
    }
}

#[derive(Clone)]
struct RemoteTarget {
    raw: String,
    ws_url: String,
    http_base: url::Url,
}

impl RemoteTarget {
    fn parse(raw: &str) -> Result<Self, OverlayError> {
        let mut http_base = url::Url::parse(raw)
            .map_err(|_| OverlayError::new("invalid-url", "远控地址无法解析。"))?;
        if http_base.scheme() != "http" && http_base.scheme() != "https" {
            return Err(OverlayError::new(
                "invalid-url",
                "远控地址需要以 http:// 或 https:// 开头。",
            ));
        }
        if http_base.host_str().is_none() {
            return Err(OverlayError::new("invalid-url", "远控地址缺少主机名。"));
        }
        let mut ws = http_base.clone();
        ws.set_scheme(if http_base.scheme() == "https" {
            "wss"
        } else {
            "ws"
        })
        .map_err(|_| OverlayError::new("invalid-url", "无法创建远控连接地址。"))?;
        ws.set_path("/ws");
        ws.set_fragment(None);
        http_base.set_path("/");
        http_base.set_fragment(None);
        Ok(Self {
            raw: raw.to_string(),
            ws_url: ws.to_string(),
            http_base,
        })
    }

    fn api_url(&self, path: &str) -> url::Url {
        let mut url = self.http_base.clone();
        url.set_path(path);
        // The pairing token lives in the query string and authorizes both the
        // socket and the quick-question upload endpoints.
        url.set_query(self.http_base.query());
        url.set_fragment(None);
        url
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default()
}

fn overlay(app: &AppHandle) -> std::sync::Arc<VrOverlay> {
    app.state::<AppState>().vr_overlay.clone()
}

fn current_settings(app: &AppHandle) -> Settings {
    let state = app.state::<AppState>();
    let runtime = state
        .runtime
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    runtime.settings.clone()
}

fn current_remote_url(app: &AppHandle) -> Option<String> {
    let state = app.state::<AppState>();
    let runtime = state
        .runtime
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    runtime.remote_url.clone()
}

/// Follow the remote page's light/dark theme in the standalone overlay.
pub fn set_theme(app: &AppHandle, theme: &str) {
    let next = if theme.eq_ignore_ascii_case("light") {
        "light"
    } else {
        "dark"
    };
    let overlay = overlay(app);
    let changed = {
        let mut current = overlay
            .theme
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if current.as_str() == next {
            false
        } else {
            *current = next.to_string();
            true
        }
    };
    if changed {
        let _ = app.emit(THEME_EVENT, next);
    }
}

/// Follow the remote page's accent color in the standalone overlay.
pub fn set_accent(app: &AppHandle, accent: &str) {
    let next = sanitize_accent(accent);
    let overlay = overlay(app);
    let changed = {
        let mut current = overlay
            .accent
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if current.as_str() == next {
            false
        } else {
            *current = next.clone();
            true
        }
    };
    if changed {
        let _ = app.emit(ACCENT_EVENT, next);
    }
}

fn sanitize_accent(raw: &str) -> String {
    let value = raw.trim();
    let Some(hex) = value.strip_prefix('#') else {
        return String::new();
    };
    if matches!(hex.len(), 3 | 6 | 8) && hex.chars().all(|character| character.is_ascii_hexdigit())
    {
        format!("#{}", hex.to_ascii_lowercase())
    } else {
        String::new()
    }
}

/// Open or close the overlay and keep its WebSocket in sync with the active
/// remote page. Safe to call after any settings/remote change; unrelated calls
/// do nothing.
pub fn sync(app: &AppHandle) {
    let overlay = overlay(app);
    let _guard = overlay
        .sync_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let (remote_url, settings, generation) = {
        let state = app.state::<AppState>();
        let runtime = state
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            runtime.remote_url.clone(),
            runtime.settings.clone(),
            runtime.generation,
        )
    };

    let enabled = settings.replace_clipboard_with_vr && settings.vr_overlay_enabled;
    let should_show = enabled && remote_url.is_some();

    if should_show {
        if let Err(error) = ensure_window(app) {
            logging::warn(&format!("VR 悬浮窗创建失败: {error}"));
            return;
        }
        if let Some(raw_url) = remote_url {
            ensure_connection(app, &raw_url, generation);
        }
    } else {
        stop_connection(app);
        close_window(app);
    }
}

fn ensure_window(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        let _ = window.show();
        return Ok(());
    }

    let data_dir = paths::cache_dir().join("Webview").join("vr-overlay");
    std::fs::create_dir_all(&data_dir)
        .map_err(|error| format!("无法创建悬浮窗缓存目录（{error}）。"))?;
    let overlay_ua = overlay_user_agent();

    let builder =
        WebviewWindowBuilder::new(app, WINDOW_LABEL, WebviewUrl::App("overlay.html".into()))
            .title("DSH VR Overlay")
            .inner_size(OVERLAY_WIDTH, OVERLAY_HEIGHT)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .visible(false)
            .user_agent(&overlay_ua)
            .background_color(Color(0, 0, 0, 0))
            .data_directory(data_dir)
            .on_permission_request(|_, _| PermissionResponse::Allow)
            .disable_drag_drop_handler();

    #[cfg(all(windows, debug_assertions))]
    let builder = builder.additional_browser_args("--remote-debugging-port=9224");

    let window = builder
        .build()
        .map_err(|error| format!("无法创建 VR 悬浮窗（{error}）。"))?;
    if let Ok(mut collapsed) = app.state::<AppState>().vr_overlay.collapsed.lock() {
        *collapsed = false;
    }

    #[cfg(target_os = "linux")]
    crate::linux_webview::install_overlay_media_permissions(&window);

    position_window(app, &window);
    window
        .show()
        .map_err(|error| format!("无法显示 VR 悬浮窗（{error}）。"))?;

    let close_app = app.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let app = close_app.clone();
            std::thread::spawn(move || {
                if let Err(error) = close_by_user(&app) {
                    logging::warn(&format!("关闭 VR 悬浮窗时保存设置失败: {error}"));
                }
            });
        }
    });

    logging::info("VR 悬浮窗已创建");
    Ok(())
}

fn position_window(app: &AppHandle, window: &WebviewWindow) {
    let Ok(Some(monitor)) = app.primary_monitor() else {
        let _ = window.center();
        return;
    };
    let work = monitor.work_area();
    let scale = monitor.scale_factor();
    let width = (OVERLAY_WIDTH * scale).round() as i32;
    let height = (OVERLAY_HEIGHT * scale).round() as i32;
    let margin = (OVERLAY_MARGIN * scale).round() as i32;
    let x = work.position.x + work.size.width as i32 - width - margin;
    let y = work.position.y + work.size.height as i32 - height - margin;
    let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
}

fn close_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        overlay(app).wake.shutdown();
        let _ = window.destroy();
        logging::info("VR 悬浮窗已关闭");
    }
}

fn ensure_connection(app: &AppHandle, raw_url: &str, generation: u64) {
    let target = match RemoteTarget::parse(raw_url) {
        Ok(target) => target,
        Err(error) => {
            overlay(app).update(app, |status| {
                status.connected = false;
                status.connecting = false;
                status.voice_ready = false;
                status.error_code = error.code;
                status.error = error.message;
            });
            return;
        }
    };

    let key = format!("{}#{generation}", target.raw);
    let overlay = overlay(app);
    let mut connection = overlay
        .connection
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if connection.key == key
        && connection
            .task
            .as_ref()
            .is_some_and(|task| !task.inner().is_finished())
    {
        return;
    }
    if let Some(task) = connection.task.take() {
        task.abort();
    }
    connection.sender = None;
    connection.key = key;
    drop(connection);

    overlay.update(app, |status| {
        status.connected = false;
        status.connecting = true;
        status.voice_ready = false;
        status.allow_images = false;
        status.phase = "idle".to_string();
        status.question.clear();
        status.answer.clear();
        status.error.clear();
        status.error_code.clear();
        status.empty = false;
        status.stopped = false;
        status.pending = false;
        status.session_id = None;
        status.workspace_id = None;
    });

    let (sender, receiver) = mpsc::unbounded_channel();
    let task = tauri::async_runtime::spawn(run_connection(app.clone(), target, receiver));
    let mut connection = overlay
        .connection
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    connection.sender = Some(sender);
    connection.task = Some(task);
}

fn stop_connection(app: &AppHandle) {
    let overlay = overlay(app);
    let mut connection = overlay
        .connection
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(task) = connection.task.take() {
        task.abort();
    }
    connection.sender = None;
    connection.key.clear();
    drop(connection);

    overlay.update(app, |status| {
        status.connected = false;
        status.connecting = false;
        status.voice_ready = false;
        status.phase = "idle".to_string();
        status.question.clear();
        status.answer.clear();
        status.error.clear();
        status.error_code = "disconnected".to_string();
        status.empty = false;
        status.stopped = false;
        status.pending = false;
        status.session_id = None;
    });
}

async fn run_connection(
    app: AppHandle,
    target: RemoteTarget,
    mut receiver: mpsc::UnboundedReceiver<String>,
) {
    let mut retry_seconds = 1u64;
    loop {
        let mut request = match target.ws_url.clone().into_client_request() {
            Ok(request) => request,
            Err(error) => {
                logging::warn(&format!("VR 悬浮窗连接请求无效: {error}"));
                tokio::time::sleep(Duration::from_secs(retry_seconds)).await;
                retry_seconds = (retry_seconds * 2).min(10);
                continue;
            }
        };
        match HeaderValue::from_str(&overlay_user_agent()) {
            Ok(value) => {
                request.headers_mut().insert(USER_AGENT, value);
            }
            Err(error) => {
                logging::warn(&format!("VR 悬浮窗 User-Agent 无效: {error}"));
            }
        }
        match tokio_tungstenite::connect_async(request).await {
            Ok((websocket, _response)) => {
                retry_seconds = 1;
                logging::info("VR 悬浮窗已连接远控页面");
                overlay(&app).update(&app, |status| {
                    status.connected = true;
                    status.connecting = false;
                    status.error.clear();
                    status.error_code.clear();
                    status.phase = "idle".to_string();
                    status.question.clear();
                    status.answer.clear();
                    status.empty = false;
                    status.stopped = false;
                    status.pending = false;
                    status.session_id = None;
                    status.workspace_id = None;
                });
                let reason = run_socket(&app, websocket, &mut receiver).await;
                logging::info(&format!("VR 悬浮窗连接结束: {reason}"));
                overlay(&app).update(&app, |status| {
                    status.connected = false;
                    status.connecting = false;
                    status.voice_ready = false;
                    status.phase = "idle".to_string();
                    status.error_code = "disconnected".to_string();
                    status.error.clear();
                    status.session_id = None;
                    status.pending = false;
                });
            }
            Err(error) => {
                logging::warn(&format!("VR 悬浮窗连接失败: {error}"));
                overlay(&app).update(&app, |status| {
                    status.connected = false;
                    status.connecting = false;
                    status.voice_ready = false;
                    status.phase = "idle".to_string();
                    status.error_code = "connect-failed".to_string();
                    status.error.clear();
                    status.session_id = None;
                });
            }
        }

        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(retry_seconds)) => {}
            _ = receiver.recv() => {}
        }
        retry_seconds = (retry_seconds * 2).min(10);
    }
}

async fn run_socket(
    app: &AppHandle,
    websocket: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    receiver: &mut mpsc::UnboundedReceiver<String>,
) -> String {
    let (mut writer, mut reader) = websocket.split();
    let mut heartbeat = tokio::time::interval(WS_HEARTBEAT);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut watchdog = tokio::time::interval(Duration::from_secs(10));
    watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_frame = tokio::time::Instant::now();

    loop {
        tokio::select! {
            message = reader.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        last_frame = tokio::time::Instant::now();
                        handle_server_text(app, &text);
                    }
                    Some(Ok(Message::Binary(_))) => {
                        last_frame = tokio::time::Instant::now();
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        last_frame = tokio::time::Instant::now();
                        if writer.send(Message::Pong(payload)).await.is_err() {
                            return "pong send failed".to_string();
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {
                        last_frame = tokio::time::Instant::now();
                    }
                    Some(Ok(Message::Close(frame))) => {
                        return format!("closed ({frame:?})");
                    }
                    Some(Ok(Message::Frame(_))) => {}
                    Some(Err(error)) => return format!("read error: {error}"),
                    None => return "stream ended".to_string(),
                }
            }
            command = receiver.recv() => {
                let Some(command) = command else {
                    return "command channel closed".to_string();
                };
                if writer.send(Message::Text(command.into())).await.is_err() {
                    return "send failed".to_string();
                }
            }
            _ = heartbeat.tick() => {
                let ping = json!({ "type": "ping" }).to_string();
                if writer.send(Message::Text(ping.into())).await.is_err() {
                    return "heartbeat failed".to_string();
                }
            }
            _ = watchdog.tick() => {
                if last_frame.elapsed() > WS_STALE_AFTER {
                    return "connection went silent".to_string();
                }
            }
        }
    }
}

fn handle_server_text(app: &AppHandle, text: &str) {
    let Ok(frame) = serde_json::from_str::<Value>(text) else {
        return;
    };
    let Some(kind) = frame.get("type").and_then(Value::as_str) else {
        return;
    };

    // `welcome` carries the console settings under `settings`; later
    // `settings` pushes put the same payload under `data`. Both contain the
    // effective theme and page accent. The overlay uses the accent for its
    // microphone level fill.
    let remote_settings = if kind == "settings" {
        frame.get("data").or_else(|| frame.get("settings"))
    } else {
        frame.get("settings")
    };
    if let Some(settings) = remote_settings {
        if let Some(theme) = settings.get("theme").and_then(Value::as_str) {
            set_theme(app, theme);
        }
        if let Some(accent) = settings.get("pageThemeColor").and_then(Value::as_str) {
            set_accent(app, accent);
        }
    }

    match kind {
        "welcome" => {
            overlay(app).update(app, |status| {
                if let Some(settings) = frame.get("settings") {
                    apply_quickqa_settings(status, settings);
                }
                status.connected = true;
                status.connecting = false;
                status.error.clear();
                status.error_code.clear();
                status.phase = "idle".to_string();
                status.question.clear();
                status.answer.clear();
                status.empty = false;
                status.stopped = false;
                status.pending = false;
                status.session_id = None;
            });
        }
        "settings" => {
            if let Some(settings) = frame.get("data").or_else(|| frame.get("settings")) {
                overlay(app).update(app, |status| apply_quickqa_settings(status, settings));
            }
        }
        "quickqa-state" => {
            overlay(app).update(app, |status| apply_quickqa_state(status, &frame));
        }
        "quickqa-delta" => {
            if let Some(delta) = frame.get("text").and_then(Value::as_str) {
                if !delta.is_empty() {
                    overlay(app).update(app, |status| {
                        status.answer.push_str(delta);
                        status.phase = "streaming".to_string();
                        status.empty = false;
                        status.stopped = false;
                    });
                }
            }
        }
        "quickqa-pending" => {
            overlay(app).update(app, |status| {
                status.pending = frame.get("clear").and_then(Value::as_bool) != Some(true);
            });
        }
        "error" => {
            let message = frame
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("远控页面返回了错误。");
            overlay(app).update(app, |status| {
                status.error = message.to_string();
                status.error_code = "remote-error".to_string();
            });
        }
        "token" => {
            // A rotated token is only needed for future connections. The
            // current page is still authorized; keep this socket alive.
            logging::info("VR 悬浮窗收到新的远控访问令牌（仅保留当前连接）");
        }
        "pong" => {}
        _ => {}
    }
}

fn apply_quickqa_settings(status: &mut OverlayStatus, settings: &Value) {
    let Some(quickqa) = settings.get("quickqa") else {
        return;
    };
    if let Some(value) = quickqa.get("voiceReady").and_then(Value::as_bool) {
        status.voice_ready = value;
    }
    if let Some(value) = quickqa.get("allowImages").and_then(Value::as_bool) {
        status.allow_images = value;
    }
    if status.session_id.is_none() {
        if let Some(value) = quickqa
            .get("defaultWorkspaceId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            status.workspace_id = Some(value.to_string());
        }
    }
}

fn apply_quickqa_state(status: &mut OverlayStatus, frame: &Value) {
    let Some(phase) = frame.get("phase").and_then(Value::as_str) else {
        return;
    };
    if let Some(value) = frame.get("sessionId").and_then(Value::as_str) {
        status.session_id = Some(value.to_string());
    }
    if let Some(value) = frame.get("workspaceId").and_then(Value::as_str) {
        if !value.is_empty() {
            status.workspace_id = Some(value.to_string());
        }
    }
    if let Some(value) = frame.get("question").and_then(Value::as_str) {
        status.question = value.to_string();
    }
    if let Some(value) = frame.get("error").and_then(Value::as_str) {
        if !value.is_empty() {
            status.error = value.to_string();
            status.error_code = "quickqa-error".to_string();
        }
    }

    match phase {
        "thinking" => {
            status.answer.clear();
            status.empty = false;
            status.stopped = false;
            status.pending = false;
            status.error.clear();
            status.error_code.clear();
        }
        "streaming" => {
            status.empty = false;
            status.stopped = false;
        }
        "done" => {
            status.empty = frame.get("empty").and_then(Value::as_bool) == Some(true);
            status.stopped = frame.get("stopped").and_then(Value::as_bool) == Some(true);
        }
        "error" => {
            status.answer.clear();
            status.error_code = "quickqa-error".to_string();
            status.session_id = None;
        }
        _ => {}
    }
    status.phase = phase.to_string();
}
fn validate_image_id(value: Option<String>) -> Result<Option<String>, OverlayError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let value = value.trim().to_string();
    if value.is_empty() {
        return Ok(None);
    }
    if value.len() > 128
        || !value.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
    {
        return Err(OverlayError::new(
            "invalid-image",
            "截图标识无效，请重新截图。",
        ));
    }
    Ok(Some(value))
}

#[tauri::command]
pub fn get_vr_overlay_state(app: AppHandle) -> OverlayBootstrap {
    let settings = current_settings(&app);
    OverlayBootstrap {
        language: settings.language,
        theme: overlay(&app).theme(),
        reduce_motion: settings.reduce_motion,
        microphone_label: settings.microphone_label,
        delay_vr_capture: settings.delay_vr_capture,
        wake_word: settings.vr_overlay_wake_word,
        wake_tokens: settings.vr_overlay_wake_tokens,
        avatar: settings.vr_overlay_avatar,
        accent: overlay(&app).accent(),
        status: overlay(&app).status(),
    }
}

#[tauri::command]
pub fn vr_overlay_ask(
    app: AppHandle,
    text: String,
    image_id: Option<String>,
) -> Result<(), OverlayError> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err(OverlayError::new("empty-question", "请先说话再发送。"));
    }
    if text.chars().count() > MAX_QUESTION_CHARS {
        return Err(OverlayError::new(
            "question-too-long",
            "问题太长，请缩短后重试。",
        ));
    }
    let image_id = validate_image_id(image_id)?;
    let status = overlay(&app).status();
    if !status.connected {
        return Err(OverlayError::new(
            "remote-not-connected",
            "请先连接远控页面。",
        ));
    }
    if !status.voice_ready {
        return Err(OverlayError::new(
            "voice-not-ready",
            "远控页面还没有准备好语音输入。",
        ));
    }

    let frame = if let Some(session_id) = status.session_id.clone() {
        let mut frame = json!({
            "type": "quickqa-ask",
            "text": text,
            "sessionId": session_id,
        });
        if let Some(image_id) = &image_id {
            frame["imageId"] = json!(image_id);
        }
        frame
    } else if let Some(workspace_id) = status
        .workspace_id
        .clone()
        .filter(|value| !value.is_empty())
    {
        let mut frame = json!({
            "type": "quickqa-ask",
            "text": text,
            "workspaceId": workspace_id,
        });
        if let Some(image_id) = &image_id {
            frame["imageId"] = json!(image_id);
        }
        frame
    } else {
        return Err(OverlayError::new(
            "workspace-missing",
            "远控页面没有可用的工作区，请先在远控页面中选择。",
        ));
    };

    if !overlay(&app).send_text(frame.to_string()) {
        return Err(OverlayError::new(
            "connection-lost",
            "远控页面连接已断开，请稍后重试。",
        ));
    }
    overlay(&app).update(&app, |status| {
        status.phase = "thinking".to_string();
        status.question = text;
        status.answer.clear();
        status.error.clear();
        status.error_code.clear();
        status.empty = false;
        status.stopped = false;
        status.pending = false;
    });
    Ok(())
}

#[tauri::command]
pub fn vr_overlay_stop(app: AppHandle) -> Result<(), OverlayError> {
    let status = overlay(&app).status();
    if !status.connected {
        return Err(OverlayError::new(
            "remote-not-connected",
            "请先连接远控页面。",
        ));
    }
    if status.session_id.is_some()
        && (status.phase == "thinking" || status.phase == "streaming")
        && !overlay(&app).send_text(json!({ "type": "quickqa-stop" }).to_string())
    {
        return Err(OverlayError::new(
            "connection-lost",
            "远控页面连接已断开，请稍后重试。",
        ));
    }
    Ok(())
}

#[tauri::command]
pub fn vr_overlay_reset(app: AppHandle) -> Result<(), OverlayError> {
    let status = overlay(&app).status();
    if status.connected && status.session_id.is_some() {
        let _ = overlay(&app).send_text(json!({ "type": "quickqa-reset" }).to_string());
    }
    overlay(&app).update(&app, |status| {
        status.phase = "idle".to_string();
        status.question.clear();
        status.answer.clear();
        status.error.clear();
        status.error_code.clear();
        status.empty = false;
        status.stopped = false;
        status.pending = false;
        status.session_id = None;
    });
    Ok(())
}
#[tauri::command]
pub async fn vr_overlay_transcribe(app: AppHandle, audio: String) -> Result<String, OverlayError> {
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(audio.as_bytes())
        .map_err(|_| OverlayError::new("invalid-audio", "录音数据无效，请重试。"))?;
    if decoded.len() < 44 {
        return Err(OverlayError::new("speech-empty", "没有识别到语音。"));
    }
    if decoded.len() > MAX_AUDIO_BYTES {
        return Err(OverlayError::new("too-large", "录音太长，请缩短后重试。"));
    }
    let raw_url = current_remote_url(&app)
        .ok_or_else(|| OverlayError::new("remote-not-connected", "请先连接远控页面。"))?;
    let target = RemoteTarget::parse(&raw_url)?;
    let value = post_json(
        &target,
        "/api/quickqa/transcribe",
        "audio/wav",
        decoded,
        "transcribe-failed",
    )
    .await?;
    let text = value
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if text.is_empty() {
        return Err(OverlayError::new("speech-empty", "没有识别到语音。"));
    }
    logging::info(&format!(
        "VR 悬浮窗语音识别完成: {} 字",
        text.chars().count()
    ));
    Ok(text)
}

#[tauri::command]
pub async fn vr_overlay_capture(app: AppHandle) -> Result<OverlayCapture, OverlayError> {
    let settings = current_settings(&app);
    if !settings.replace_clipboard_with_vr {
        return Err(OverlayError::new(
            "capture-disabled",
            "请先在设置中开启「替换剪切板为 VR 截图」。",
        ));
    }
    let raw_url = current_remote_url(&app)
        .ok_or_else(|| OverlayError::new("remote-not-connected", "请先连接远控页面。"))?;
    let target = RemoteTarget::parse(&raw_url)?;
    let state = app.state::<AppState>();
    let lock = state.capture_lock.clone();

    let png = tauri::async_runtime::spawn_blocking(move || {
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        capture::capture(&settings)
    })
    .await
    .map_err(|error| OverlayError::new("capture-failed", format!("截图任务中断（{error}）。")))?
    .map_err(|message| {
        logging::warn(&format!("VR 悬浮窗截图失败: {message}"));
        OverlayError::new("capture-failed", message)
    })?;

    let preview_source = png.clone();
    let (thumbnail, preview, preview_width, preview_height) =
        tauri::async_runtime::spawn_blocking(move || make_preview(&preview_source))
            .await
            .map_err(|error| {
                OverlayError::new("capture-failed", format!("截图处理中断（{error}）。"))
            })?
            .map_err(|message| {
                logging::warn(&format!("VR 悬浮窗截图预览失败: {message}"));
                OverlayError::new("capture-failed", "无法生成截图预览。")
            })?;

    let value = post_json(
        &target,
        "/api/quickqa/attachment",
        "image/png",
        png,
        "upload-failed",
    )
    .await?;
    let image_id = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| OverlayError::new("upload-failed", "远控页面没有返回截图标识。"))?
        .to_string();

    logging::info("VR 悬浮窗截图已上传到远控页面");
    Ok(OverlayCapture {
        image_id,
        thumbnail,
        preview,
        preview_width,
        preview_height,
    })
}

#[tauri::command]
pub fn vr_overlay_set_collapsed(app: AppHandle, collapsed: bool) -> Result<(), OverlayError> {
    let overlay = overlay(&app);
    let mut state = overlay
        .collapsed
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if *state == collapsed {
        return Ok(());
    }
    *state = collapsed;
    drop(state);
    logging::info(if collapsed {
        "VR 悬浮窗已收起（窗口尺寸保持不变）"
    } else {
        "VR 悬浮窗已展开"
    });
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct OverlayAvatar {
    pub filename: String,
    pub data_url: String,
}

#[tauri::command]
pub async fn vr_overlay_wake_prepare(app: AppHandle) -> Result<(), OverlayError> {
    let overlay = overlay(&app);
    tauri::async_runtime::spawn_blocking(move || overlay.wake.prepare())
        .await
        .map_err(|error| {
            OverlayError::new(
                "wake-model-failed",
                format!("唤醒词准备任务中断（{error}）。"),
            )
        })?
        .map_err(|code| {
            logging::warn(&format!("唤醒词模型加载失败: {code}"));
            OverlayError::new(&code, "唤醒词模型未能加载，请重试；长按麦克风仍可说话。")
        })
}

#[tauri::command]
pub async fn vr_overlay_wake_audio(app: AppHandle, audio: String) -> Result<bool, OverlayError> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(audio.as_bytes())
        .map_err(|_| OverlayError::new("invalid-audio", "唤醒音频无效。"))?;
    if bytes.is_empty() || bytes.len() % 2 != 0 || bytes.len() > 512 * 1024 {
        return Err(OverlayError::new("invalid-audio", "唤醒音频长度无效。"));
    }
    let samples: Vec<f32> = bytes
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0)
        .collect();
    let settings = current_settings(&app);
    let overlay = overlay(&app);
    tauri::async_runtime::spawn_blocking(move || {
        overlay.wake.process(
            &settings.vr_overlay_wake_tokens,
            &settings.vr_overlay_wake_word,
            &samples,
        )
    })
    .await
    .map_err(|error| {
        OverlayError::new(
            "wake-model-failed",
            format!("唤醒词识别任务中断（{error}）。"),
        )
    })?
    .map_err(|code| OverlayError::new(&code, "唤醒词识别暂不可用。"))
}

#[tauri::command]
pub fn vr_overlay_wake_reset(app: AppHandle) {
    overlay(&app).wake.reset();
}

#[tauri::command]
pub fn vr_overlay_avatar(app: AppHandle) -> Option<String> {
    let settings = current_settings(&app);
    read_avatar_data_url(&settings.vr_overlay_avatar)
}

#[tauri::command]
pub async fn vr_overlay_set_avatar(
    app: AppHandle,
    data: String,
) -> Result<OverlayAvatar, OverlayError> {
    let (bytes, extension) = decode_avatar_data_url(&data)?;
    tauri::async_runtime::spawn_blocking(move || save_avatar(&app, &bytes, extension))
        .await
        .map_err(|error| {
            OverlayError::new(
                "avatar-save-failed",
                format!("头像保存任务中断（{error}）。"),
            )
        })?
}

#[tauri::command]
pub async fn vr_overlay_clear_avatar(app: AppHandle) -> Result<(), OverlayError> {
    tauri::async_runtime::spawn_blocking(move || clear_avatar(&app))
        .await
        .map_err(|error| {
            OverlayError::new(
                "avatar-save-failed",
                format!("头像清除任务中断（{error}）。"),
            )
        })?
}

#[tauri::command]
pub fn vr_overlay_log(_app: AppHandle, message: String) {
    let message: String = message.chars().take(300).collect();
    logging::info(&format!("VR 悬浮窗: {message}"));
}

pub fn emit_settings(app: &AppHandle) {
    let settings = current_settings(app);
    let payload = OverlaySettingsPayload {
        language: settings.language,
        reduce_motion: settings.reduce_motion,
        microphone_label: settings.microphone_label,
        delay_vr_capture: settings.delay_vr_capture,
        wake_word: settings.vr_overlay_wake_word,
        wake_tokens: settings.vr_overlay_wake_tokens,
        avatar: settings.vr_overlay_avatar,
    };
    let _ = app.emit(SETTINGS_EVENT, payload);
}
fn close_by_user(app: &AppHandle) -> Result<(), OverlayError> {
    let (next_settings, was_enabled) = {
        let state = app.state::<AppState>();
        let mut runtime = state
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let was_enabled = runtime.settings.vr_overlay_enabled;
        runtime.settings.vr_overlay_enabled = false;
        runtime.settings.sanitize();
        (runtime.settings.clone(), was_enabled)
    };
    let _ = app.emit(SETTING_EVENT, false);
    let saved = settings::save(&next_settings);
    sync(app);
    if was_enabled {
        logging::info("VR 悬浮窗被用户关闭，已同时关闭设置项");
    }
    saved.map_err(|message| OverlayError::new("save-failed", message))
}

fn avatar_dir() -> PathBuf {
    paths::data_dir().join("Overlay")
}

fn decode_avatar_data_url(data: &str) -> Result<(Vec<u8>, &'static str), OverlayError> {
    let (header, payload) = data
        .split_once(',')
        .ok_or_else(|| OverlayError::new("avatar-invalid", "图片内容无效，请重新选择。"))?;
    let (extension, expected_magic) = match header {
        "data:image/png;base64" => ("png", &b"\x89PNG\r\n\x1a\n"[..]),
        "data:image/webp;base64" => ("webp", &b"RIFF"[..]),
        _ => {
            return Err(OverlayError::new(
                "avatar-type",
                "请选择 PNG 或 WebP 图片。",
            ))
        }
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.as_bytes())
        .map_err(|_| OverlayError::new("avatar-invalid", "图片内容无效，请重新选择。"))?;
    if bytes.is_empty() {
        return Err(OverlayError::new(
            "avatar-invalid",
            "图片内容为空，请重新选择。",
        ));
    }
    if bytes.len() > MAX_AVATAR_BYTES {
        return Err(OverlayError::new(
            "avatar-too-large",
            "图片太大，请选择小于 8 MB 的图片。",
        ));
    }
    if !bytes.starts_with(expected_magic)
        || (extension == "webp" && bytes.get(8..12).is_none_or(|magic| magic != b"WEBP"))
    {
        return Err(OverlayError::new(
            "avatar-invalid",
            "图片格式与扩展名不一致，请重新选择。",
        ));
    }
    Ok((bytes, extension))
}

fn avatar_file_name(bytes: &[u8], extension: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let hash = format!("{:x}", hasher.finalize());
    format!("avatar-{}.{}", &hash[..16], extension)
}

fn save_avatar(
    app: &AppHandle,
    bytes: &[u8],
    extension: &'static str,
) -> Result<OverlayAvatar, OverlayError> {
    let dir = avatar_dir();
    std::fs::create_dir_all(&dir).map_err(|error| {
        OverlayError::new(
            "avatar-save-failed",
            format!("无法创建头像目录（{error}）。"),
        )
    })?;
    let filename = avatar_file_name(bytes, extension);
    let path = dir.join(&filename);
    std::fs::write(&path, bytes).map_err(|error| {
        OverlayError::new("avatar-save-failed", format!("无法保存头像（{error}）。"))
    })?;

    let (next_settings, previous) = {
        let state = app.state::<AppState>();
        let mut runtime = state
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = runtime.settings.vr_overlay_avatar.clone();
        runtime.settings.vr_overlay_avatar = filename.clone();
        runtime.settings.sanitize();
        (runtime.settings.clone(), previous)
    };
    if let Err(message) = settings::save(&next_settings) {
        let state = app.state::<AppState>();
        let mut runtime = state
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        runtime.settings.vr_overlay_avatar = previous.clone();
        let _ = std::fs::remove_file(&path);
        return Err(OverlayError::new("avatar-save-failed", message));
    }
    remove_old_avatars(&dir, &filename);
    if !previous.is_empty() && previous != filename {
        let _ = std::fs::remove_file(dir.join(previous));
    }
    let data_url = avatar_data_url(bytes, extension);
    emit_settings(app);
    logging::info("VR 悬浮窗头像已更新");
    Ok(OverlayAvatar { filename, data_url })
}

fn clear_avatar(app: &AppHandle) -> Result<(), OverlayError> {
    let (next_settings, previous) = {
        let state = app.state::<AppState>();
        let mut runtime = state
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = runtime.settings.vr_overlay_avatar.clone();
        runtime.settings.vr_overlay_avatar.clear();
        runtime.settings.sanitize();
        (runtime.settings.clone(), previous)
    };
    if let Err(message) = settings::save(&next_settings) {
        let state = app.state::<AppState>();
        let mut runtime = state
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        runtime.settings.vr_overlay_avatar = previous.clone();
        return Err(OverlayError::new("avatar-save-failed", message));
    }
    if !previous.is_empty() {
        let _ = std::fs::remove_file(avatar_dir().join(previous));
    }
    emit_settings(app);
    logging::info("VR 悬浮窗头像已恢复默认");
    Ok(())
}

fn remove_old_avatars(dir: &std::path::Path, keep: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name != keep
            && name.starts_with("avatar-")
            && (name.ends_with(".png") || name.ends_with(".webp"))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn read_avatar_data_url(filename: &str) -> Option<String> {
    if filename.is_empty() || crate::settings::sanitize_avatar_name(filename) != filename {
        return None;
    }
    let path = avatar_dir().join(filename);
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_AVATAR_BYTES {
        return None;
    }
    let extension = if filename.ends_with(".webp") {
        "webp"
    } else if filename.ends_with(".png") {
        "png"
    } else {
        return None;
    };
    Some(avatar_data_url(&bytes, extension))
}

fn avatar_data_url(bytes: &[u8], extension: &str) -> String {
    let mime = if extension == "webp" {
        "image/webp"
    } else {
        "image/png"
    };
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

fn make_preview(png: &[u8]) -> Result<(String, String, u32, u32), String> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|error| format!("无法读取截图（{error}）。"))?;
    let thumbnail = image.thumbnail(160, 160);
    let thumbnail = jpeg_data_url(&thumbnail, 82)?;
    let (width, height) = (image.width(), image.height());
    let max = 1800u32;
    let preview = if width > max || height > max {
        image.resize(max, max, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let preview_width = preview.width();
    let preview_height = preview.height();
    let preview = jpeg_data_url(&preview, 86)?;
    Ok((thumbnail, preview, preview_width, preview_height))
}

fn jpeg_data_url(image: &image::DynamicImage, quality: u8) -> Result<String, String> {
    let mut bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality);
    encoder
        .encode_image(image)
        .map_err(|error| format!("无法编码截图预览（{error}）。"))?;
    Ok(format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

async fn post_json(
    target: &RemoteTarget,
    path: &str,
    content_type: &str,
    body: Vec<u8>,
    default_error: &str,
) -> Result<Value, OverlayError> {
    let url = target.api_url(path);
    let client = reqwest::Client::builder()
        .no_proxy()
        .user_agent(overlay_user_agent())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(HTTP_TIMEOUT)
        .build()
        .map_err(|error| {
            OverlayError::new(default_error, format!("无法准备网络连接（{error}）。"))
        })?;
    let response = client
        .post(url.clone())
        .header(reqwest::header::CONTENT_TYPE, content_type)
        .body(body)
        .send()
        .await
        .map_err(|error| {
            logging::warn(&format!(
                "VR 悬浮窗请求失败 {}: {error}",
                logging::redact_url(url.as_str())
            ));
            OverlayError::new(
                default_error,
                "无法连接远控页面，请确认页面仍可访问后重试。",
            )
        })?;
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|error| OverlayError::new(default_error, format!("读取响应失败（{error}）。")))?;
    let value = serde_json::from_slice::<Value>(&bytes).unwrap_or_else(|_| json!({}));
    if !status.is_success() {
        let message = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("远控页面拒绝了请求。");
        logging::warn(&format!(
            "VR 悬浮窗请求被拒绝 {}: HTTP {}",
            logging::redact_url(url.as_str()),
            status.as_u16()
        ));
        return Err(map_http_error(status.as_u16(), message, default_error));
    }
    Ok(value)
}

fn map_http_error(status: u16, message: &str, default_error: &str) -> OverlayError {
    let (code, fallback) = match status {
        401 | 403 => (
            "unauthorized",
            "远控页面拒绝访问，请在连接页重新输入完整地址。",
        ),
        404 => ("endpoint-missing", "远控页面版本过旧，缺少语音或截图接口。"),
        409 if default_error == "upload-failed" => {
            ("image-not-allowed", "远控页面当前不接受图片。")
        }
        409 => ("voice-not-ready", "远控页面还没有准备好语音输入。"),
        413 => ("too-large", "录音或图片太大，请缩短后重试。"),
        415 => ("unsupported-media", "录音格式不受支持，请重试。"),
        422 => ("speech-empty", "没有识别到语音。"),
        499 => ("canceled", "操作已取消。"),
        _ => (default_error, "远控页面暂时无法完成请求，请重试。"),
    };
    OverlayError::new(
        code,
        if message.is_empty() {
            fallback
        } else {
            message
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_target_builds_ws_and_api_urls_with_token() {
        let target = RemoteTarget::parse("http://192.168.1.20:38765/?token=secret").unwrap();
        assert_eq!(target.ws_url, "ws://192.168.1.20:38765/ws?token=secret");
        assert_eq!(
            target.api_url("/api/quickqa/transcribe").as_str(),
            "http://192.168.1.20:38765/api/quickqa/transcribe?token=secret"
        );
    }

    #[test]
    fn remote_target_uses_wss_for_https() {
        let target = RemoteTarget::parse("https://example.com/remote?token=t").unwrap();
        assert_eq!(target.ws_url, "wss://example.com/ws?token=t");
    }

    #[test]
    fn image_id_validation_accepts_host_ids() {
        assert_eq!(
            validate_image_id(Some("Abc-123_x".to_string())).unwrap(),
            Some("Abc-123_x".to_string())
        );
        assert!(validate_image_id(Some("bad/id".to_string())).is_err());
    }

    #[test]
    fn accent_validation_accepts_hex_and_rejects_other_values() {
        assert_eq!(sanitize_accent("#ABC"), "#abc");
        assert_eq!(sanitize_accent(" #112233 "), "#112233");
        assert_eq!(sanitize_accent("#11223344"), "#11223344");
        assert_eq!(sanitize_accent("red"), "");
        assert_eq!(sanitize_accent("rgb(1,2,3)"), "");
        assert_eq!(sanitize_accent("#12345"), "");
    }

    #[test]
    fn quickqa_state_resets_answer_when_thinking() {
        let mut status = OverlayStatus {
            answer: "old".to_string(),
            session_id: Some("s".to_string()),
            ..OverlayStatus::default()
        };
        apply_quickqa_state(
            &mut status,
            &json!({"phase":"thinking","question":"hello","sessionId":"s"}),
        );
        assert_eq!(status.phase, "thinking");
        assert_eq!(status.question, "hello");
        assert!(status.answer.is_empty());
    }
}
