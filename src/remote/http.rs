//! HTTP/JSON server for the remote-control API, built on axum.
//!
//! Handlers block on the UI thread's reply channels, so each request runs on
//! the blocking pool and never stalls the async runtime.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::Duration,
};

use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{MethodRouter, get, post},
};
use serde_json::{Value, json};

use super::{
    EXPORT_REPLY_TIMEOUT, ExportRequest, NodeQuery, Shared, UI_REPLY_TIMEOUT, UiAction, UiNode,
    UiReply, UiRequest, UiValue,
};

const MAX_BODY_BYTES: usize = 1024 * 1024;
const TREE_WAIT: Duration = Duration::from_secs(2);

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
        ("/tree", get(tree)),
        ("/action", post(action)),
        ("/ui", post(action)),
        ("/command", post(action)),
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

async fn tree(State(shared): State<Arc<Shared>>, uri: Uri) -> Response {
    let params = parse_query(uri.query().unwrap_or_default());
    blocking(move || tree_response(&shared, &params)).await
}

async fn action(State(shared): State<Arc<Shared>>, body: Bytes) -> Response {
    blocking(move || action_response(&shared, &body)).await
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
                "GET /tree": "read the egui accessibility tree; optional filters: id, label, context, role, action, value, index, contains",
                "POST /action": "invoke an action: {action, target, value?}",
                "POST /export": "render the current frame to a PNG: {path}"
            },
            "actions": ["click", "focus", "blur", "set_value", "increment", "decrement", "show", "hide", "toggle"],
            "target": [
                "\"123456789\" or 123456789 (node id from /tree)",
                "{ \"label\": \"重置\" }",
                "{ \"context\": \"速度\" }",
                "{ \"role\": \"Button\", \"label\": \"重置\" }",
                "{ \"role\": \"Button\", \"index\": 0 }"
            ],
            "examples": [
                "curl http://127.0.0.1:27182/health",
                "curl http://127.0.0.1:27182/tree",
                "curl -X POST http://127.0.0.1:27182/action -d '{\"action\":\"click\",\"target\":{\"label\":\"重置\"}}'",
                "curl -X POST http://127.0.0.1:27182/action -d '{\"action\":\"set_value\",\"target\":{\"role\":\"SpinButton\",\"index\":0},\"value\":2000}'",
                "curl -X POST http://127.0.0.1:27182/export -d '{\"path\":\"/tmp/volanik.png\"}'"
            ]
        }),
    )
}

fn health_response(shared: &Shared) -> Response {
    shared.confirm();
    let tree = shared.tree();
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "confirmed": shared.is_confirmed(),
            "active": shared.is_active(),
            "uptime_seconds": shared.uptime().as_secs_f64(),
            "tree_ready": tree.is_some(),
            "frame": tree.as_ref().map(|tree| tree.frame),
            "visible": tree.as_ref().map(|tree| tree.visible),
            "nodes": tree.as_ref().map(|tree| tree.nodes.len()),
        }),
    )
}

fn tree_response(shared: &Shared, params: &HashMap<String, String>) -> Response {
    let Some(tree) = shared.wait_tree(TREE_WAIT) else {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "tree_unavailable",
            "the UI tree is not ready yet; is the window visible?",
        );
    };

    let query = match query_from_params(params) {
        Ok(query) => query,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, "invalid_query", message),
    };

    json_response(StatusCode::OK, tree.to_json(&query))
}

fn action_response(shared: &Shared, body: &[u8]) -> Response {
    let body = match parse_json_body(body) {
        Ok(body) => body,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, "invalid_json", message),
    };

    let Some(action_name) = body.get("action").and_then(Value::as_str) else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "missing_action",
            "body needs an \"action\" string",
        );
    };
    let Some(action) = UiAction::parse(action_name) else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "unknown_action",
            format!(
                "unknown action {action_name:?}; expected one of: click, focus, blur, set_value, increment, decrement, show, hide, toggle"
            ),
        );
    };

    if action.is_visibility() {
        let (tx, rx) = mpsc::channel();
        if let Err(message) = shared.enqueue_ui(UiRequest::new(action, None, None, tx)) {
            return error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", message);
        }
        return wait_ui(rx, action);
    }

    let Some(tree) = shared.wait_tree(TREE_WAIT) else {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "tree_unavailable",
            "the UI tree is not ready yet; is the window visible?",
        );
    };

    let query = match target_query(&body) {
        Ok(query) => query,
        Err(message) => return error_response(StatusCode::BAD_REQUEST, "invalid_target", message),
    };
    let node = match tree.resolve_for(&query, action.capability()) {
        Ok(node) => node,
        Err(message) => {
            return error_response(StatusCode::NOT_FOUND, "target_not_found", message);
        }
    };

    if let Some(capability) = action.capability()
        && !node
            .actions
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(capability))
    {
        return error_response(
            StatusCode::BAD_REQUEST,
            "unsupported_action",
            format!(
                "node {} ({}) does not support {capability}; supported actions: [{}]",
                node.id,
                node.role,
                node.actions.join(", ")
            ),
        );
    }

    let value = match action {
        UiAction::SetValue => match parse_ui_value(&body, node) {
            Ok(value) => Some(value),
            Err(message) => {
                return error_response(StatusCode::BAD_REQUEST, "invalid_value", message);
            }
        },
        _ => None,
    };

    let (tx, rx) = mpsc::channel();
    if let Err(message) = shared.enqueue_ui(UiRequest::new(action, Some(node.id), value, tx)) {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", message);
    }
    wait_ui(rx, action)
}

fn wait_ui(receiver: mpsc::Receiver<Result<UiReply, String>>, action: UiAction) -> Response {
    match receiver.recv_timeout(UI_REPLY_TIMEOUT) {
        Ok(Ok(reply)) => json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "action": action.as_str(),
                "frame": reply.frame,
                "node": reply.node.as_ref().map(UiNode::to_json),
            }),
        ),
        Ok(Err(message)) => error_response(StatusCode::CONFLICT, "action_failed", message),
        Err(mpsc::RecvTimeoutError::Timeout) => error_response(
            StatusCode::GATEWAY_TIMEOUT,
            "timeout",
            format!(
                "the UI did not handle the action within {:.1}s",
                UI_REPLY_TIMEOUT.as_secs_f32()
            ),
        ),
        Err(mpsc::RecvTimeoutError::Disconnected) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "channel_closed",
            "the UI thread is shutting down",
        ),
    }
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

fn parse_ui_value(body: &Value, node: &UiNode) -> Result<UiValue, String> {
    let value = match body.get("value") {
        Some(Value::Number(number)) => UiValue::Number(
            number
                .as_f64()
                .ok_or_else(|| "value is not a finite number".to_owned())?,
        ),
        Some(Value::String(text)) => UiValue::Text(text.clone()),
        Some(other) => {
            return Err(format!("value must be a number or a string, got {other}"));
        }
        None => {
            return Err("set_value needs a \"value\" field".to_owned());
        }
    };

    let numeric_role = matches!(node.role.as_str(), "Slider" | "SpinButton");
    let text_role = matches!(
        node.role.as_str(),
        "TextInput"
            | "MultilineTextInput"
            | "SearchInput"
            | "PasswordInput"
            | "EmailInput"
            | "UrlInput"
            | "PhoneNumberInput"
    );

    match (value, numeric_role, text_role) {
        (UiValue::Text(text), true, _) => {
            text.trim()
                .parse::<f64>()
                .map(UiValue::Number)
                .map_err(|_| {
                    format!(
                        "node {} is a {} and expects a numeric value",
                        node.id, node.role
                    )
                })
        }
        (UiValue::Number(number), _, true) => Ok(UiValue::Text(number.to_string())),
        (value, _, _) => Ok(value),
    }
}

fn target_query(body: &Value) -> Result<NodeQuery, String> {
    let mut query = NodeQuery::default();
    match body.get("target") {
        Some(Value::Object(map)) => fill_query(&mut query, map)?,
        Some(Value::String(id)) => query.id = Some(parse_id(id)?),
        Some(Value::Number(number)) => {
            query.id = Some(
                number
                    .as_u64()
                    .ok_or_else(|| "target id must be a non-negative integer".to_owned())?,
            );
        }
        Some(Value::Null) | None => {
            let Some(map) = body.as_object() else {
                return Err("target must be a node id or an object".to_owned());
            };
            if !["id", "label", "text", "context", "role", "value"]
                .iter()
                .any(|key| map.contains_key(*key))
            {
                return Err(
                    "body needs a \"target\": an id string/number, or {\"label\":...} / {\"role\":..., \"index\":...}"
                        .to_owned(),
                );
            }
            fill_query(&mut query, map)?;
        }
        Some(other) => {
            return Err(format!(
                "target must be a node id or an object, got {other}"
            ));
        }
    }

    if query.id.is_none()
        && query.label.is_none()
        && query.context.is_none()
        && query.role.is_none()
        && query.value.is_none()
    {
        return Err("target needs at least one of: id, label, context, role, value".to_owned());
    }

    Ok(query)
}

fn fill_query(query: &mut NodeQuery, map: &serde_json::Map<String, Value>) -> Result<(), String> {
    if let Some(value) = map.get("id") {
        query.id = Some(match value {
            Value::String(id) => parse_id(id)?,
            Value::Number(number) => number
                .as_u64()
                .ok_or_else(|| "target id must be a non-negative integer".to_owned())?,
            _ => return Err("target id must be a string or a number".to_owned()),
        });
    }
    if let Some(value) = map.get("label").or_else(|| map.get("text")) {
        query.label = Some(
            value
                .as_str()
                .ok_or_else(|| "label must be a string".to_owned())?
                .to_owned(),
        );
    }
    if let Some(value) = map.get("context") {
        query.context = Some(
            value
                .as_str()
                .ok_or_else(|| "context must be a string".to_owned())?
                .to_owned(),
        );
    }
    if let Some(value) = map.get("role") {
        query.role = Some(
            value
                .as_str()
                .ok_or_else(|| "role must be a string".to_owned())?
                .to_owned(),
        );
    }
    if let Some(value) = map.get("action") {
        query.action = Some(
            value
                .as_str()
                .ok_or_else(|| "action filter must be a string".to_owned())?
                .to_owned(),
        );
    }
    if let Some(value) = map.get("value") {
        query.value = Some(
            value
                .as_str()
                .ok_or_else(|| "value filter must be a string".to_owned())?
                .to_owned(),
        );
    }
    if let Some(value) = map.get("index") {
        query.index = Some(
            value
                .as_u64()
                .ok_or_else(|| "index must be a non-negative integer".to_owned())?
                as usize,
        );
    }
    if let Some(value) = map.get("contains") {
        query.contains = value
            .as_bool()
            .ok_or_else(|| "contains must be a boolean".to_owned())?;
    }
    Ok(())
}

fn query_from_params(params: &HashMap<String, String>) -> Result<NodeQuery, String> {
    let mut query = NodeQuery::default();
    if let Some(value) = params.get("id") {
        query.id = Some(parse_id(value)?);
    }
    query.label = params.get("label").or_else(|| params.get("text")).cloned();
    query.context = params.get("context").cloned();
    query.role = params.get("role").cloned();
    query.action = params.get("action").cloned();
    query.value = params.get("value").cloned();
    if let Some(value) = params.get("index") {
        query.index = Some(
            value
                .parse::<usize>()
                .map_err(|_| format!("index must be a non-negative integer, got {value:?}"))?,
        );
    }
    if let Some(value) = params.get("contains") {
        query.contains = matches!(value.as_str(), "1" | "true" | "yes");
    }
    Ok(query)
}

fn parse_id(value: &str) -> Result<u64, String> {
    let value = value.trim();
    let parsed = if let Some(hex) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16)
    } else {
        value.parse::<u64>()
    };
    parsed.map_err(|_| format!("invalid node id {value:?}"))
}

fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
        .collect()
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                output.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hi = hex_value(bytes[index + 1]);
                let lo = hex_value(bytes[index + 2]);
                if let (Some(hi), Some(lo)) = (hi, lo) {
                    output.push((hi << 4) | lo);
                    index += 3;
                } else {
                    output.push(bytes[index]);
                    index += 1;
                }
            }
            byte => {
                output.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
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
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::{Condvar, Mutex};
    use std::time::Instant;

    fn test_shared() -> Arc<Shared> {
        let (ui_tx, _ui_rx) = mpsc::channel();
        let (export_tx, _export_rx) = mpsc::channel();
        Arc::new(Shared {
            state: Mutex::new(super::super::RemoteState::default()),
            ready: Condvar::new(),
            ui_tx,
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

        let (status, body) = get("/tree/");
        assert_eq!(status, 503, "{body}");
        assert!(body.contains("tree_unavailable"));

        let (status, _) = get("/nope");
        assert_eq!(status, 404);

        let (status, _) = request(
            addr,
            "OPTIONS /tree HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        );
        assert_eq!(status, 204);

        let (status, body) = request(
            addr,
            "POST /action HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
        );
        assert_eq!(status, 400, "{body}");
        assert!(body.contains("missing_action"));

        let (status, body) = request(
            addr,
            "POST /export HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno",
        );
        assert_eq!(status, 400, "{body}");
        assert!(body.contains("invalid_json"));
    }
}
