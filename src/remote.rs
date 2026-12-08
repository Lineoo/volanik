//! Remote control for the running app.
//!
//! The app exposes a small HTTP/JSON server. Remote clients can ask the
//! renderer to write the current frame to a PNG file.
//!
//! The server listens on `127.0.0.1:27182` by default. Set
//! `VOLANIK_REMOTE_ADDR` to listen elsewhere, e.g. `0.0.0.0:27182`.

use std::{
    net::ToSocketAddrs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use winit::event_loop::EventLoopProxy;

use crate::{Volanik, control::Control};

const DEFAULT_ADDR: &str = "127.0.0.1:27182";

/// How long an HTTP request waits for a frame to be rendered and written.
const EXPORT_REPLY_TIMEOUT: Duration = Duration::from_secs(30);

const MAX_BODY_BYTES: usize = 1024 * 1024;

/// The remote-control server.
pub struct Remote {
    shared: Arc<Shared>,
    rx: tokio::sync::mpsc::Receiver<Messenger>,
    export_rx: Receiver<ExportRequest>,
}

struct Shared {
    active: AtomicBool,
    tx: tokio::sync::mpsc::Sender<Messenger>,
    export_tx: Sender<ExportRequest>,
    proxy: Option<EventLoopProxy>,
    started: Instant,
}

impl Remote {
    /// Bind the HTTP server and start accepting connections.
    pub fn start(proxy: EventLoopProxy) -> std::io::Result<Self> {
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let (export_tx, export_rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            active: AtomicBool::new(false),
            tx,
            export_tx,
            proxy: Some(proxy),
            started: Instant::now(),
        });

        let server = Arc::clone(&shared);
        thread::Builder::new()
            .name("volanik-remote".to_owned())
            .spawn(move || serve(server))?;

        Ok(Self {
            shared,
            rx,
            export_rx,
        })
    }

    /// A handle with no server attached, used when binding fails.
    pub fn disabled() -> Self {
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let (export_tx, export_rx) = mpsc::channel();
        Self {
            shared: Arc::new(Shared {
                active: AtomicBool::new(false),
                tx,
                export_tx,
                proxy: None,
                started: Instant::now(),
            }),
            rx,
            export_rx,
        }
    }

    pub fn take(&mut self) -> Vec<Messenger> {
        self.rx.try_recv().into_iter().collect::<Vec<_>>()
    }

    /// Take all queued frame-export requests, rejecting ones that waited too long.
    pub fn take_export_requests(&self) -> Vec<ExportRequest> {
        let mut out = Vec::new();
        while let Ok(request) = self.export_rx.try_recv() {
            if request.created.elapsed() > EXPORT_REPLY_TIMEOUT {
                request.fail("request expired before a frame could be exported");
            } else {
                out.push(request);
            }
        }
        out
    }

    pub fn is_active(&self) -> bool {
        self.shared.is_active()
    }

    pub fn deactivate(&self) {
        self.shared.deactivate();
    }
}

impl Shared {
    fn wake(&self) {
        if let Some(proxy) = &self.proxy {
            proxy.wake_up();
        }
    }

    async fn enqueue(&self, msg: Messenger) -> Result<(), String> {
        self.tx
            .send(msg)
            .await
            .map_err(|_| "remote control is shutting down".to_owned())?;
        self.wake();
        Ok(())
    }

    fn enqueue_export(&self, request: ExportRequest) -> Result<(), String> {
        self.export_tx
            .send(request)
            .map_err(|_| "remote control is shutting down".to_owned())?;
        self.wake();
        Ok(())
    }

    fn activate(&self) {
        if !self.active.swap(true, Ordering::AcqRel) {
            self.wake();
        }
    }

    fn deactivate(&self) {
        if self.active.swap(false, Ordering::AcqRel) {
            self.wake();
        }
    }

    fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn uptime(&self) -> Duration {
        self.started.elapsed()
    }
}

fn serve(shared: Arc<Shared>) {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_io()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            log::error!("remote: failed to start the async runtime: {error}");
            return;
        }
    };

    if let Err(error) = runtime.block_on(serve_main(shared)) {
        log::error!("remote: server stopped: {error}");
    }
}

async fn serve_main(shared: Arc<Shared>) -> std::io::Result<()> {
    let configured = std::env::var("VOLANIK_REMOTE_ADDR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_ADDR.to_owned());
    let address = configured
        .to_socket_addrs()
        .map_err(|error| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("invalid VOLANIK_REMOTE_ADDR {configured:?}: {error}"),
            )
        })?
        .next()
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("VOLANIK_REMOTE_ADDR {configured:?} resolved to no address"),
            )
        })?;

    let listener = tokio::net::TcpListener::bind(address).await?;
    let local_addr = listener.local_addr()?;

    log::info!("remote control listening on http://{local_addr}");

    let public = Router::new()
        .route("/", get(help))
        .route("/help", get(help))
        .route("/health", get(health));
    let gated = Router::new()
        .route("/export", post(export))
        .route("/control", get(get_control).put(put_control))
        .route("/overlay", get(get_overlay).put(put_overlay))
        .route("/reload", post(reload))
        .layer(middleware::from_fn_with_state(shared.clone(), gate));
    let router = public
        .merge(gated)
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn(cors))
        .with_state(shared);
    axum::serve(listener, router).await
}

async fn cors(request: Request, next: Next) -> Response {
    // Answer preflight requests before routing or confirmation checks.
    let mut response = if request.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(request).await
    };
    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, PUT, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type"),
    );
    response
}

async fn gate(State(shared): State<Arc<Shared>>, request: Request, next: Next) -> Response {
    if !shared.is_active() {
        return error_response(
            StatusCode::FORBIDDEN,
            "inactive",
            "remote control is not activated; call GET /health once first",
        );
    }
    next.run(request).await
}

async fn fallback() -> Response {
    error_response(
        StatusCode::NOT_FOUND,
        "not_found",
        "unknown endpoint; GET / for the API description",
    )
}

async fn help(State(shared): State<Arc<Shared>>) -> Response {
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "name": "volanik remote",
            "version": env!("CARGO_PKG_VERSION"),
            "active": shared.is_active(),
            "uptime": shared.uptime().as_secs_f64(),
            "endpoints": {
                "GET /health": "activate remote control (first call) and report status",
                "GET /control": "return the current control state",
                "PUT /control": "replace the control state with the posted JSON",
                "GET /overlay": "return whether the debug overlay is visible",
                "PUT /overlay": "show or hide the debug overlay: {visible}",
                "POST /export": "render the current frame to a PNG: {path}",
                "POST /reload": "reload and rebuild all shaders (debug only)"
            },
            "examples": [
                "curl http://127.0.0.1:27182/health",
                "curl http://127.0.0.1:27182/control",
                "curl -X PUT http://127.0.0.1:27182/control -d @control.json",
                "curl -X PUT http://127.0.0.1:27182/overlay -d '{\"visible\":false}'",
                "curl -X POST http://127.0.0.1:27182/export -d '{\"path\":\"target/headless/volanik.png\"}'",
                "curl -X POST http://127.0.0.1:27182/reload"
            ]
        }),
    )
}

async fn health(State(shared): State<Arc<Shared>>) -> Response {
    shared.activate();
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "active": shared.is_active(),
            "uptime": shared.uptime().as_secs_f64(),
        }),
    )
}

async fn export(State(shared): State<Arc<Shared>>, body: Bytes) -> Response {
    let body = match parse_json_body(&body) {
        Ok(body) => body,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, "invalid_json", message),
    };

    let Some(raw_path) = body
        .get("path")
        .or_else(|| body.get("file"))
        .and_then(Value::as_str)
    else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "missing_path",
            "body needs a \"path\" string, e.g. {\"path\":\"target/headless/volanik.png\"}",
        );
    };
    if raw_path.trim().is_empty() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "missing_path",
            "\"path\" must not be empty",
        );
    }

    let path = absolute_path(expand_home(raw_path.trim()));
    let (tx, rx) = mpsc::channel();
    let request = ExportRequest {
        path,
        created: Instant::now(),
        reply: tx,
    };

    if let Err(message) = shared.enqueue_export(request) {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", message);
    }

    match tokio::task::spawn_blocking(move || rx.recv_timeout(EXPORT_REPLY_TIMEOUT)).await {
        Ok(Ok(Ok(reply))) => json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "format": "png",
                "path": reply.path.display().to_string(),
                "width": reply.width,
                "height": reply.height,
            }),
        ),
        Ok(Ok(Err(message))) => {
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "export_failed", message)
        }
        Ok(Err(mpsc::RecvTimeoutError::Timeout)) => error_response(
            StatusCode::GATEWAY_TIMEOUT,
            "timeout",
            format!(
                "no frame was exported within {:.1}s; the window may be occluded or minimized",
                EXPORT_REPLY_TIMEOUT.as_secs_f32()
            ),
        ),
        Ok(Err(mpsc::RecvTimeoutError::Disconnected)) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "channel_closed",
            "the renderer is shutting down",
        ),
        Err(error) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            format!("request handler panicked: {error}"),
        ),
    }
}

/// A queued frame-export request.
pub struct ExportRequest {
    pub path: PathBuf,
    created: Instant,
    reply: Sender<Result<ExportReply, String>>,
}

struct ExportReply {
    path: PathBuf,
    width: u32,
    height: u32,
}

impl ExportRequest {
    pub fn succeed(self, width: u32, height: u32) {
        let _ = self.reply.send(Ok(ExportReply {
            path: self.path,
            width,
            height,
        }));
    }

    pub fn fail(self, message: impl Into<String>) {
        let _ = self.reply.send(Err(message.into()));
    }
}

async fn get_control(State(shared): State<Arc<Shared>>) -> Response {
    dispatch(shared, |volanik| {
        json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "control": volanik.control,
            }),
        )
    })
    .await
}

async fn put_control(State(shared): State<Arc<Shared>>, body: Bytes) -> Response {
    let body = match parse_json_body(&body) {
        Ok(body) => body,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, "invalid_json", message),
    };
    let control = match serde_json::from_value::<Control>(body) {
        Ok(control) => control,
        Err(error) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                "invalid_control",
                format!("body is not a valid control state: {error}"),
            );
        }
    };

    dispatch(shared, move |volanik| {
        volanik.control = control;
        json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "control": volanik.control,
            }),
        )
    })
    .await
}

async fn get_overlay(State(shared): State<Arc<Shared>>) -> Response {
    dispatch(shared, |volanik| {
        json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "visible": volanik.overlay.is_visible(),
            }),
        )
    })
    .await
}

async fn put_overlay(State(shared): State<Arc<Shared>>, body: Bytes) -> Response {
    let body = match parse_json_body(&body) {
        Ok(body) => body,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, "invalid_json", message),
    };
    let Some(visible) = body.get("visible").and_then(Value::as_bool) else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "missing_visible",
            "body needs a \"visible\" boolean, e.g. {\"visible\":false}",
        );
    };

    dispatch(shared, move |volanik| {
        volanik.overlay.set_visible(visible);
        json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "visible": volanik.overlay.is_visible(),
            }),
        )
    })
    .await
}

async fn reload(State(shared): State<Arc<Shared>>) -> Response {
    dispatch(shared, move |volanik| {
        let kit = volanik.render.kit();
        volanik.skybox.reload(kit);
        volanik.cloud.reload(kit);
        volanik.terrain.reload(kit);
        json_response(
            StatusCode::OK,
            json!({
                "ok": true,
            }),
        )
    })
    .await
}

async fn dispatch(
    shared: Arc<Shared>,
    fun: impl FnOnce(&mut Volanik) -> Response + Send + 'static,
) -> Response {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let request = Messenger {
        fun: Box::new(fun),
        reply: tx,
    };

    if let Err(message) = shared.enqueue(request).await {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", message);
    }

    match rx.await {
        Ok(response) => response,
        Err(error) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            format!("request handler panicked: {error}"),
        ),
    }
}

pub struct Messenger {
    fun: Box<dyn FnOnce(&mut Volanik) -> Response + Send + 'static>,
    reply: tokio::sync::oneshot::Sender<Response>,
}

impl Messenger {
    pub fn consume(self, volanik: &mut Volanik) {
        let _ = self.reply.send((self.fun)(volanik));
    }
}

// utils //

fn parse_json_body(body: &[u8]) -> Result<Value, String> {
    if body.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(body).map_err(|error| format!("invalid JSON body: {error}"))
}

fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return Path::new(&home).join(rest);
    }
    PathBuf::from(path)
}

fn absolute_path(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&path))
            .unwrap_or(path)
    }
}

fn json_response(status: StatusCode, value: Value) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(value),
    )
        .into_response()
}

fn error_response(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    json_response(
        status,
        json!({
            "ok": false,
            "error": {
                "code": code,
                "message": message.into(),
            }
        }),
    )
}
