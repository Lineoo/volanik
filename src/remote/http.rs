//! A tiny HTTP/1.1 + JSON server for the remote-control API.
//!
//! This intentionally uses only `std` networking and `serde_json`: the app
//! should not pull in an async runtime just to expose a local control socket.

use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use serde_json::{Value, json};

use super::{
    EXPORT_REPLY_TIMEOUT, ExportRequest, NodeQuery, Shared, UI_REPLY_TIMEOUT, UiAction, UiNode,
    UiReply, UiRequest, UiValue,
};

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const TREE_WAIT: Duration = Duration::from_secs(2);

pub(crate) fn serve(listener: TcpListener, shared: Arc<Shared>) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let shared = Arc::clone(&shared);
                let _ = thread::Builder::new()
                    .name("volanik-remote-http".to_owned())
                    .spawn(move || handle_connection(stream, shared));
            }
            Err(error) => log::warn!("remote: failed to accept connection: {error}"),
        }
    }
}

fn handle_connection(mut stream: TcpStream, shared: Arc<Shared>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let response = match read_request(&mut stream) {
        Ok(request) => match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            route(&request, &shared)
        })) {
            Ok(response) => response,
            Err(_) => error_response(500, "internal_error", "request handler panicked"),
        },
        Err((status, message)) => error_response(status, "bad_request", message),
    };

    if let Err(error) = write_response(&mut stream, &response) {
        log::debug!("remote: failed to write response: {error}");
    }
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    body: Vec<u8>,
}

struct Response {
    status: u16,
    body: Vec<u8>,
}

fn read_request(stream: &mut TcpStream) -> Result<Request, (u16, String)> {
    let mut data = Vec::new();
    let mut chunk = [0u8; 8192];

    let header_end = loop {
        if data.len() > MAX_HEADER_BYTES {
            return Err((431, "request headers too large".to_owned()));
        }
        let read = stream
            .read(&mut chunk)
            .map_err(|error| (400, format!("failed to read request: {error}")))?;
        if read == 0 {
            return Err((400, "connection closed before request headers".to_owned()));
        }
        data.extend_from_slice(&chunk[..read]);
        if let Some(position) = find_bytes(&data, b"\r\n\r\n") {
            break position;
        }
    };

    let head = String::from_utf8_lossy(&data[..header_end]);
    let mut lines = head.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| (400, "missing request line".to_owned()))?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| (400, "missing HTTP method".to_owned()))?
        .to_ascii_uppercase();
    let target = parts
        .next()
        .ok_or_else(|| (400, "missing request target".to_owned()))?;

    let mut content_length = 0usize;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("content-length") {
            content_length = value.trim().parse::<usize>().map_err(|_| {
                (
                    400,
                    format!("invalid Content-Length header: {:?}", value.trim()),
                )
            })?;
        }
    }
    if content_length > MAX_BODY_BYTES {
        return Err((413, "request body too large".to_owned()));
    }

    let mut body = data[(header_end + 4)..].to_vec();
    while body.len() < content_length {
        let read = stream
            .read(&mut chunk)
            .map_err(|error| (400, format!("failed to read request body: {error}")))?;
        if read == 0 {
            return Err((400, "connection closed before request body".to_owned()));
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(content_length);

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    // Absolute-form targets (as used by proxies) are not supported, but
    // stripping a scheme authority keeps them usable.
    let path = if let Some(rest) = path.strip_prefix("http://") {
        rest.find('/').map(|index| &rest[index..]).unwrap_or("/")
    } else if let Some(rest) = path.strip_prefix("https://") {
        rest.find('/').map(|index| &rest[index..]).unwrap_or("/")
    } else {
        path
    };

    Ok(Request {
        method,
        path: path.trim_end_matches('/').to_owned(),
        query: parse_query(query),
        body,
    })
}

fn write_response(stream: &mut TcpStream, response: &Response) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {} {}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         Cache-Control: no-store\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         \r\n",
        response.status,
        reason(response.status),
        response.body.len(),
    );
    stream.write_all(head.as_bytes())?;
    if !response.body.is_empty() {
        stream.write_all(&response.body)?;
    }
    stream.flush()
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Unknown",
    }
}

fn route(request: &Request, shared: &Shared) -> Response {
    if request.method == "OPTIONS" {
        return Response {
            status: 204,
            body: Vec::new(),
        };
    }
    if request.method == "GET" && (request.path.is_empty() || request.path == "/help") {
        return help(shared);
    }
    if request.method == "GET" && request.path == "/health" {
        return health(shared);
    }
    if !shared.ensure_active() {
        return error_response(
            403,
            "unconfirmed",
            "remote control is not confirmed; call GET /health once first",
        );
    }

    match request.method.as_str() {
        "GET" if request.path == "/tree" => tree(request, shared),
        "POST"
            if request.path == "/action" || request.path == "/ui" || request.path == "/command" =>
        {
            action(request, shared)
        }
        "POST"
            if request.path == "/export"
                || request.path == "/screenshot"
                || request.path == "/frame/export" =>
        {
            export(request, shared)
        }
        _ => error_response(
            404,
            "not_found",
            "unknown endpoint; GET / for the API description",
        ),
    }
}

fn help(shared: &Shared) -> Response {
    json_response(
        200,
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

fn health(shared: &Shared) -> Response {
    shared.confirm();
    let tree = shared.tree();
    json_response(
        200,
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

fn tree(request: &Request, shared: &Shared) -> Response {
    let Some(tree) = shared.wait_tree(TREE_WAIT) else {
        return error_response(
            503,
            "tree_unavailable",
            "the UI tree is not ready yet; is the window visible?",
        );
    };

    let query = match query_from_params(&request.query) {
        Ok(query) => query,
        Err(message) => return error_response(400, "invalid_query", message),
    };

    json_response(200, tree.to_json(&query))
}

fn action(request: &Request, shared: &Shared) -> Response {
    let body = match parse_json_body(&request.body) {
        Ok(body) => body,
        Err(message) => return error_response(400, "invalid_json", message),
    };

    let Some(action_name) = body.get("action").and_then(Value::as_str) else {
        return error_response(400, "missing_action", "body needs an \"action\" string");
    };
    let Some(action) = UiAction::parse(action_name) else {
        return error_response(
            400,
            "unknown_action",
            format!(
                "unknown action {action_name:?}; expected one of: click, focus, blur, set_value, increment, decrement, show, hide, toggle"
            ),
        );
    };

    if action.is_visibility() {
        let (tx, rx) = mpsc::channel();
        if let Err(message) = shared.enqueue_ui(UiRequest::new(action, None, None, tx)) {
            return error_response(503, "unavailable", message);
        }
        return wait_ui(rx, action);
    }

    let Some(tree) = shared.wait_tree(TREE_WAIT) else {
        return error_response(
            503,
            "tree_unavailable",
            "the UI tree is not ready yet; is the window visible?",
        );
    };

    let query = match target_query(&body) {
        Ok(query) => query,
        Err(message) => return error_response(400, "invalid_target", message),
    };
    let node = match tree.resolve_for(&query, action.capability()) {
        Ok(node) => node,
        Err(message) => return error_response(404, "target_not_found", message),
    };

    if let Some(capability) = action.capability()
        && !node
            .actions
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(capability))
    {
        return error_response(
            400,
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
            Err(message) => return error_response(400, "invalid_value", message),
        },
        _ => None,
    };

    let (tx, rx) = mpsc::channel();
    if let Err(message) = shared.enqueue_ui(UiRequest::new(action, Some(node.id), value, tx)) {
        return error_response(503, "unavailable", message);
    }
    wait_ui(rx, action)
}

fn wait_ui(receiver: mpsc::Receiver<Result<UiReply, String>>, action: UiAction) -> Response {
    match receiver.recv_timeout(UI_REPLY_TIMEOUT) {
        Ok(Ok(reply)) => json_response(
            200,
            json!({
                "ok": true,
                "action": action.as_str(),
                "frame": reply.frame,
                "node": reply.node.as_ref().map(UiNode::to_json),
            }),
        ),
        Ok(Err(message)) => error_response(409, "action_failed", message),
        Err(mpsc::RecvTimeoutError::Timeout) => error_response(
            504,
            "timeout",
            format!(
                "the UI did not handle the action within {:.1}s",
                UI_REPLY_TIMEOUT.as_secs_f32()
            ),
        ),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            error_response(500, "channel_closed", "the UI thread is shutting down")
        }
    }
}

fn export(request: &Request, shared: &Shared) -> Response {
    let body = match parse_json_body(&request.body) {
        Ok(body) => body,
        Err(message) => return error_response(400, "invalid_json", message),
    };

    let Some(raw_path) = body
        .get("path")
        .or_else(|| body.get("file"))
        .and_then(Value::as_str)
    else {
        return error_response(
            400,
            "missing_path",
            "body needs a \"path\" string, e.g. {\"path\":\"/tmp/volanik.png\"}",
        );
    };
    if raw_path.trim().is_empty() {
        return error_response(400, "missing_path", "\"path\" must not be empty");
    }

    let path = absolute_path(expand_home(raw_path.trim()));
    let (tx, rx) = mpsc::channel();
    if let Err(message) = shared.enqueue_export(ExportRequest::new(path, tx)) {
        return error_response(503, "unavailable", message);
    }

    match rx.recv_timeout(EXPORT_REPLY_TIMEOUT) {
        Ok(Ok(reply)) => json_response(
            200,
            json!({
                "ok": true,
                "format": "png",
                "path": reply.path.display().to_string(),
                "width": reply.width,
                "height": reply.height,
            }),
        ),
        Ok(Err(message)) => error_response(500, "export_failed", message),
        Err(mpsc::RecvTimeoutError::Timeout) => error_response(
            504,
            "timeout",
            format!(
                "no frame was exported within {:.1}s; the window may be occluded or minimized",
                EXPORT_REPLY_TIMEOUT.as_secs_f32()
            ),
        ),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            error_response(500, "channel_closed", "the renderer is shutting down")
        }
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

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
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

fn json_response(status: u16, value: Value) -> Response {
    Response {
        status,
        body: serde_json::to_vec(&value).unwrap_or_else(|_| {
            br#"{"ok":false,"error":{"code":"serialize_failed","message":"failed to encode JSON"}}"#
                .to_vec()
        }),
    }
}

fn error_response(status: u16, code: &str, message: impl Into<String>) -> Response {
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
