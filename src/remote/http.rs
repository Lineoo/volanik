//! HTTP/JSON server for the remote-control API, built on axum.
//!
//! Handlers block on the renderer's reply channel, so each request runs on
//! the blocking pool and never stalls the async runtime.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};

use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{MethodRouter, get, post},
};
use serde_json::{Value, json};

use super::{EXPORT_REPLY_TIMEOUT, ExportRequest, Shared};

const MAX_BODY_BYTES: usize = 1024 * 1024;

pub(crate) fn serve(listener: std::net::TcpListener, shared: Arc<Shared>) {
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
    if let Err(error) = runtime.block_on(serve_async(listener, shared)) {
        log::error!("remote: server stopped: {error}");
    }
}

async fn serve_async(listener: std::net::TcpListener, shared: Arc<Shared>) -> std::io::Result<()> {
    listener.set_nonblocking(true)?;
    let listener = tokio::net::TcpListener::from_std(listener)?;
    axum::serve(listener, router(shared)).await
}

fn router(shared: Arc<Shared>) -> Router {
    // The old handler accepted trailing slashes; route both spellings.
    fn add<S>(router: Router<S>, path: &str, method: MethodRouter<S>) -> Router<S>
    where
        S: Clone + Send + Sync + 'static,
    {
        let router = router.route(path, method.clone());
        if path == "/" {
            router
        } else {
            router.route(&format!("{path}/"), method)
        }
    }

    let gated = [
        ("/export", post(export)),
        ("/screenshot", post(export)),
        ("/frame/export", post(export)),
    ]
    .into_iter()
    .fold(Router::new(), |router, (path, method)| {
        add(router, path, method)
    })
    .layer(middleware::from_fn_with_state(
        Arc::clone(&shared),
        require_confirmed,
    ));

    let public = [
        ("/", get(help)),
        ("/help", get(help)),
        ("/health", get(health)),
    ]
    .into_iter()
    .fold(Router::new(), |router, (path, method)| {
        add(router, path, method)
    });

    public
        .merge(gated)
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn(cors))
        .with_state(shared)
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
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type"),
    );
    response
}

async fn require_confirmed(
    State(shared): State<Arc<Shared>>,
    request: Request,
    next: Next,
) -> Response {
    if !shared.ensure_active() {
        return error_response(
            StatusCode::FORBIDDEN,
            "unconfirmed",
            "remote control is not confirmed; call GET /health once first",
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

/// Run a blocking handler body on the blocking pool.
async fn blocking(f: impl FnOnce() -> Response + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(f).await {
        Ok(response) => response,
        Err(error) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            format!("request handler panicked: {error}"),
        ),
    }
}

async fn help(State(shared): State<Arc<Shared>>) -> Response {
    blocking(move || help_response(&shared)).await
}

async fn health(State(shared): State<Arc<Shared>>) -> Response {
    blocking(move || health_response(&shared)).await
}

async fn export(State(shared): State<Arc<Shared>>, body: Bytes) -> Response {
    blocking(move || export_response(&shared, &body)).await
}

fn help_response(shared: &Shared) -> Response {
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "name": "volanik remote",
            "version": env!("CARGO_PKG_VERSION"),
            "uptime_seconds": shared.uptime().as_secs_f64(),
            "confirmed": shared.is_confirmed(),
            "active": shared.is_active(),
            "endpoints": {
                "GET /health": "confirm remote control (first call) and report status",
                "POST /export": "render the current frame to a PNG: {path}"
            },
            "examples": [
                "curl http://127.0.0.1:27182/health",
                "curl -X POST http://127.0.0.1:27182/export -d '{\"path\":\"/tmp/volanik.png\"}'"
            ]
        }),
    )
}

fn health_response(shared: &Shared) -> Response {
    shared.confirm();
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "confirmed": shared.is_confirmed(),
            "active": shared.is_active(),
            "uptime_seconds": shared.uptime().as_secs_f64(),
        }),
    )
}

fn export_response(shared: &Shared, body: &[u8]) -> Response {
    let body = match parse_json_body(body) {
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
            "body needs a \"path\" string, e.g. {\"path\":\"/tmp/volanik.png\"}",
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
    if let Err(message) = shared.enqueue_export(ExportRequest::new(path, tx)) {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", message);
    }

    match rx.recv_timeout(EXPORT_REPLY_TIMEOUT) {
        Ok(Ok(reply)) => json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "format": "png",
                "path": reply.path.display().to_string(),
                "width": reply.width,
                "height": reply.height,
            }),
        ),
        Ok(Err(message)) => {
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "export_failed", message)
        }
        Err(mpsc::RecvTimeoutError::Timeout) => error_response(
            StatusCode::GATEWAY_TIMEOUT,
            "timeout",
            format!(
                "no frame was exported within {:.1}s; the window may be occluded or minimized",
                EXPORT_REPLY_TIMEOUT.as_secs_f32()
            ),
        ),
        Err(mpsc::RecvTimeoutError::Disconnected) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "channel_closed",
            "the renderer is shutting down",
        ),
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::{SocketAddr, TcpListener, TcpStream},
        sync::Mutex,
        time::{Duration, Instant},
    };

    fn test_shared() -> Arc<Shared> {
        let (export_tx, _export_rx) = mpsc::channel();
        Arc::new(Shared {
            state: Mutex::new(super::super::RemoteState::default()),
            export_tx,
            proxy: None,
            started: Instant::now(),
        })
    }

    fn request(addr: SocketAddr, raw: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        stream.write_all(raw.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let status = response.split_whitespace().nth(1).unwrap().parse().unwrap();
        let body = response.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
        (status, body)
    }

    #[test]
    fn routes_respond() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || serve(listener, test_shared()));
        while TcpStream::connect(addr).is_err() {
            std::thread::sleep(Duration::from_millis(10));
        }

        let get = |path: &str| {
            request(
                addr,
                &format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"),
            )
        };

        let (status, body) = get("/health");
        assert_eq!(status, 200, "{body}");

        let (status, body) = get("/");
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("volanik remote"));

        let (status, _) = get("/tree");
        assert_eq!(status, 404);

        let (status, _) = get("/nope");
        assert_eq!(status, 404);

        let (status, _) = request(
            addr,
            "OPTIONS /export HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        );
        assert_eq!(status, 204);

        let (status, body) = request(
            addr,
            "POST /export HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
        );
        assert_eq!(status, 400, "{body}");
        assert!(body.contains("missing_path"));

        let (status, body) = request(
            addr,
            "POST /export HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno",
        );
        assert_eq!(status, 400, "{body}");
        assert!(body.contains("invalid_json"));
    }
}
