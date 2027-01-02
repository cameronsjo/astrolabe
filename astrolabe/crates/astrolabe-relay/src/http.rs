use crate::auth::{PaneAuthStore, PaneScope, validate_host, validate_origin};
use crate::event_log::{EventBus, EventLog, LoggedEvent};
use crate::files::{FileError, read_file_checked, write_file_cas};
use astrolabe_protocol::{ClientCommand, ErrorCode};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc};

#[derive(Clone)]
pub struct HttpState {
    pub port: u16,
    pub auth: Arc<Mutex<PaneAuthStore>>,
    pub events_tx: EventBus,
    pub command_tx: Option<mpsc::UnboundedSender<ClientCommand>>,
    pub event_log: Option<Arc<Mutex<EventLog>>>,
    pub allowed_roots: Vec<PathBuf>,
    pub web_dist_dir: PathBuf,
    pub textfold_addr: String,
}

#[derive(Debug, Deserialize)]
pub struct NonceQuery {
    pub nonce: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    #[serde(rename = "lastSeq")]
    pub last_seq: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct FilePathQuery {
    pub path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutFileBody {
    pub path: String,
    pub content: String,
    pub expected_sha256: Option<String>,
    #[serde(default)]
    pub confirm_instruction_write: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FileResponseBody {
    path: String,
    content: String,
    sha256: String,
    is_instruction_file: bool,
}

fn csp_header(port: u16) -> String {
    format!(
        "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src ws://127.0.0.1:{port} http://127.0.0.1:{port}; object-src 'none'; base-uri 'none'"
    )
}

/// Every value sent for cookie `name`. A browser may send two with one name (an older
/// cookie under a wider `Path`), so each one is checked.
fn extract_cookies(headers: &HeaderMap, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in headers.get_all(header::COOKIE) {
        let Ok(raw) = raw.to_str() else { continue };
        for pair in raw.split(';') {
            if let Some((k, v)) = pair.trim().split_once('=')
                && k.trim() == name
            {
                out.push(v.trim().to_string());
            }
        }
    }
    out
}

fn has_valid_host(headers: &HeaderMap, port: u16) -> bool {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    validate_host(host, port)
}

/// Whether the request carries a live cookie of `scope`; with `target`, one issued for that
/// target (a session page or WebSocket passes its session id).
fn has_valid_scope_cookie(
    state: &HttpState,
    headers: &HeaderMap,
    scope: PaneScope,
    target: Option<&str>,
) -> bool {
    let now = Instant::now();
    let auth = state.auth.lock().unwrap();
    extract_cookies(headers, scope.cookie_name())
        .iter()
        .any(|tok| auth.verify_cookie(tok, scope, target, now))
}

fn security_headers(resp: &mut Response, port: u16) {
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_str(&csp_header(port)).expect("valid csp"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
}

fn html_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn render_spa_shell(title: &str, script_path: &str, mount_attrs: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><link rel=\"stylesheet\" href=\"/assets/app.css\"></head><body><div id=\"app\" {}></div><script type=\"module\" src=\"{}\"></script></body></html>",
        html_escape(title),
        mount_attrs,
        script_path
    )
}

fn handle_pane_page(
    state: &HttpState,
    headers: &HeaderMap,
    scope: PaneScope,
    target: Option<&str>,
    clean_location: &str,
    query: NonceQuery,
    html_body: String,
) -> Response {
    if !has_valid_host(headers, state.port) {
        return (StatusCode::FORBIDDEN, "invalid Host header").into_response();
    }

    let now = Instant::now();
    if let Some(nonce) = query.nonce {
        let redeemed = {
            let mut auth = state.auth.lock().unwrap();
            auth.redeem_nonce(&nonce, now)
        };
        let Some(r) = redeemed else {
            return (StatusCode::UNAUTHORIZED, "invalid or expired nonce").into_response();
        };
        if r.scope != scope {
            return (StatusCode::FORBIDDEN, "nonce scope mismatch").into_response();
        }
        // A nonce minted for one session never opens another session's page.
        if target.is_some_and(|t| t != r.target) {
            return (StatusCode::FORBIDDEN, "nonce target mismatch").into_response();
        }
        let mut resp = StatusCode::FOUND.into_response();
        let h = resp.headers_mut();
        h.insert(
            header::LOCATION,
            HeaderValue::from_str(clean_location).expect("valid location"),
        );
        h.insert(
            header::SET_COOKIE,
            HeaderValue::from_str(&r.set_cookie_header).expect("valid set-cookie"),
        );
        security_headers(&mut resp, state.port);
        return resp;
    }

    if !has_valid_scope_cookie(state, headers, scope, target) {
        return (StatusCode::UNAUTHORIZED, "missing or invalid pane cookie").into_response();
    }

    let mut resp = Html(html_body).into_response();
    security_headers(&mut resp, state.port);
    resp
}

/// A 404 for a session path id no session can have. The reserved `unattributed` id holds
/// every egress and hook record, so no pane page or WebSocket may read it.
fn refuse_session_id(id: &str) -> Option<Response> {
    (!crate::relay::is_valid_session_id(id))
        .then(|| (StatusCode::NOT_FOUND, "no such session").into_response())
}

async fn session_page(
    State(state): State<HttpState>,
    Path(id): Path<String>,
    Query(query): Query<NonceQuery>,
    headers: HeaderMap,
) -> Response {
    if let Some(refused) = refuse_session_id(&id) {
        return refused;
    }
    let clean = format!("/session/{id}");
    let attrs = format!("data-pane=\"session\" data-session-id=\"{}\"", html_escape(&id));
    let html = render_spa_shell(&format!("Astrolabe Session {id}"), "/assets/session.js", &attrs);
    handle_pane_page(&state, &headers, PaneScope::Session, Some(&id), &clean, query, html)
}

async fn doc_page(
    State(state): State<HttpState>,
    Path(path): Path<String>,
    Query(query): Query<NonceQuery>,
    headers: HeaderMap,
) -> Response {
    let clean = format!("/doc/{path}");
    let doc_path = if path.starts_with('/') {
        path.clone()
    } else {
        format!("/{path}")
    };
    let attrs = format!("data-pane=\"doc\" data-doc-path=\"{}\"", html_escape(&doc_path));
    let html = render_spa_shell(&format!("Astrolabe Doc {doc_path}"), "/assets/doc.js", &attrs);
    handle_pane_page(&state, &headers, PaneScope::Doc, None, &clean, query, html)
}

type AssetStamp = (SystemTime, u64);
type AssetCache = Mutex<HashMap<PathBuf, (AssetStamp, Vec<u8>)>>;

fn asset_cache() -> &'static AssetCache {
    static CACHE: OnceLock<AssetCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

async fn load_asset_cached(full: PathBuf) -> Option<Vec<u8>> {
    tokio::task::spawn_blocking(move || {
        let meta = fs::metadata(&full).ok()?;
        let stamp = (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len());
        if let Some((cached_stamp, cached_bytes)) = asset_cache()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&full)
            && *cached_stamp == stamp
        {
            return Some(cached_bytes.clone());
        }
        let bytes = fs::read(&full).ok()?;
        asset_cache()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(full, (stamp, bytes.clone()));
        Some(bytes)
    })
    .await
    .ok()
    .flatten()
}

async fn serve_asset(
    State(state): State<HttpState>,
    Path(file): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !has_valid_host(&headers, state.port) {
        return (StatusCode::FORBIDDEN, "invalid Host header").into_response();
    }
    if file.contains("..") || file.starts_with('/') || file.contains('\\') {
        return (StatusCode::FORBIDDEN, "invalid asset path").into_response();
    }
    let full = state.web_dist_dir.join(&file);
    let Some(bytes) = load_asset_cached(full).await else {
        return (StatusCode::NOT_FOUND, "asset not found").into_response();
    };
    let content_type = if file.ends_with(".js") || file.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if file.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if file.ends_with(".svg") {
        "image/svg+xml"
    } else {
        "application/octet-stream"
    };
    let mut resp = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, content_type)],
        bytes,
    )
        .into_response();
    security_headers(&mut resp, state.port);
    resp
}

fn map_file_error(err: FileError) -> Response {
    match err {
        FileError::OutsideAllowedRoots(m) | FileError::SymlinkDenied(m) => {
            (StatusCode::FORBIDDEN, m).into_response()
        }
        FileError::InstructionWriteRequiresConfirm(m) => (
            StatusCode::FORBIDDEN,
            format!("instruction file write requires confirmInstructionWrite: {m}"),
        )
            .into_response(),
        FileError::StaleCas { expected, actual } => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "stale_cas",
                "expectedSha256": expected,
                "actualSha256": actual,
            })),
        )
            .into_response(),
        FileError::NotFound(m) => (StatusCode::NOT_FOUND, m).into_response(),
        FileError::Io(m) => (StatusCode::INTERNAL_SERVER_ERROR, m).into_response(),
    }
}

async fn api_get_file(
    State(state): State<HttpState>,
    Query(query): Query<FilePathQuery>,
    headers: HeaderMap,
) -> Response {
    if !has_valid_host(&headers, state.port) {
        return (StatusCode::FORBIDDEN, "invalid Host header").into_response();
    }
    if !has_valid_scope_cookie(&state, &headers, PaneScope::Doc, None) {
        return (StatusCode::UNAUTHORIZED, "missing or invalid doc cookie").into_response();
    }
    let path = PathBuf::from(query.path);
    let roots = state.allowed_roots.clone();
    let res = tokio::task::spawn_blocking(move || read_file_checked(&path, &roots))
        .await
        .unwrap_or_else(|e| Err(FileError::Io(format!("file read task panicked: {e}"))));
    match res {
        Ok(snap) => {
            let mut resp = Json(FileResponseBody {
                path: snap.path,
                content: snap.content,
                sha256: snap.sha256,
                is_instruction_file: snap.is_instruction_file,
            })
            .into_response();
            security_headers(&mut resp, state.port);
            resp
        }
        Err(e) => map_file_error(e),
    }
}

async fn api_put_file(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(body): Json<PutFileBody>,
) -> Response {
    if !has_valid_host(&headers, state.port) {
        return (StatusCode::FORBIDDEN, "invalid Host header").into_response();
    }
    if !has_valid_scope_cookie(&state, &headers, PaneScope::Doc, None) {
        return (StatusCode::UNAUTHORIZED, "missing or invalid doc cookie").into_response();
    }
    let path = PathBuf::from(body.path);
    let content = body.content;
    let expected_sha256 = body.expected_sha256;
    let confirm = body.confirm_instruction_write;
    let roots = state.allowed_roots.clone();
    let res = tokio::task::spawn_blocking(move || {
        write_file_cas(&path, &content, expected_sha256.as_deref(), confirm, &roots)
    })
    .await
    .unwrap_or_else(|e| Err(FileError::Io(format!("file write task panicked: {e}"))));
    match res {
        Ok(snap) => {
            let mut resp = Json(FileResponseBody {
                path: snap.path,
                content: snap.content,
                sha256: snap.sha256,
                is_instruction_file: snap.is_instruction_file,
            })
            .into_response();
            security_headers(&mut resp, state.port);
            resp
        }
        Err(e) => map_file_error(e),
    }
}

/// A path as a URL query value: every byte but letters, digits, `/` and `-._~` is escaped, so a
/// `#`, `&`, `%` or line break in a file's name stays part of the name.
fn query_encode(path: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt as _;
    let mut out = String::new();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

async fn api_get_textfold(
    State(state): State<HttpState>,
    Query(query): Query<FilePathQuery>,
    headers: HeaderMap,
) -> Response {
    if !has_valid_host(&headers, state.port) {
        return (StatusCode::FORBIDDEN, "invalid Host header").into_response();
    }
    if !has_valid_scope_cookie(&state, &headers, PaneScope::Doc, None) {
        return (StatusCode::UNAUTHORIZED, "missing or invalid doc cookie").into_response();
    }
    // Validate path containment before querying textfold sidecar.
    let resolved = match crate::files::resolve_within_roots(
        std::path::Path::new(&query.path),
        &state.allowed_roots,
    ) {
        Ok(p) => p,
        Err(e) => return map_file_error(e),
    };

    let Ok(mut stream) = TcpStream::connect(&state.textfold_addr).await else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "available": false,
                "error": "textfold sidecar unreachable",
            })),
        )
            .into_response();
    };

    // HTTP/1.0, so the answer is never sent in chunks.
    let req = format!(
        "GET /api/doc?path={} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n",
        query_encode(&resolved),
        state.textfold_addr
    );
    if stream.write_all(req.as_bytes()).await.is_err() {
        return (StatusCode::BAD_GATEWAY, "textfold write error").into_response();
    }
    let mut raw = Vec::new();
    if stream.read_to_end(&mut raw).await.is_err() {
        return (StatusCode::BAD_GATEWAY, "textfold read error").into_response();
    }
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    // "HTTP/1.1 200 OK"
    if head.split(' ').nth(1) != Some("200") {
        return (StatusCode::BAD_GATEWAY, "textfold sidecar refused").into_response();
    }
    let mut resp = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        body.to_string(),
    )
        .into_response();
    security_headers(&mut resp, state.port);
    resp
}

async fn session_ws(
    State(state): State<HttpState>,
    Path(id): Path<String>,
    Query(query): Query<WsQuery>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    if let Some(refused) = refuse_session_id(&id) {
        return refused;
    }
    if !has_valid_host(&headers, state.port) {
        return (StatusCode::FORBIDDEN, "invalid Host header").into_response();
    }
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if !validate_origin(origin, state.port) {
        return (StatusCode::FORBIDDEN, "invalid Origin header").into_response();
    }
    if !has_valid_scope_cookie(&state, &headers, PaneScope::Session, Some(&id)) {
        return (StatusCode::UNAUTHORIZED, "missing or invalid session cookie").into_response();
    }

    // Subscribe BEFORE snapshotting the event log so no live event is missed between replay and live stream.
    let rx = state.events_tx.subscribe(&id);
    let last_seq = query.last_seq.unwrap_or(0);
    let window = if let Some(log) = &state.event_log {
        let guard = log.lock().unwrap_or_else(|p| p.into_inner());
        guard.replay_window(&id, last_seq)
    } else {
        crate::event_log::ReplayWindow::disabled(0, last_seq > 0)
    };

    let cmd_tx = state.command_tx.clone();
    let event_log = state.event_log.clone();
    ws.on_upgrade(move |socket| handle_ws(socket, id, rx, cmd_tx, event_log, last_seq, window))
}

/// The pane WebSocket is cookie-gated, not peer-checked, so it may only send a prompt, an
/// interrupt, or a handoff (the page's Terminal button; it can only deny pending approvals),
/// and only to the session named in its URL. The cookie is not bound to a session, so the URL
/// check keeps a page to the session it shows, not a hostile caller to one session. Mode,
/// model and effort changes go through the GUI-checked `session.sock`: a permission-mode
/// change can stop approvals reaching the operator.
fn ws_command_allowed(cmd: &ClientCommand, pane_session: &str) -> bool {
    match cmd {
        ClientCommand::PromptSend { session_id, .. }
        | ClientCommand::TurnAbort { session_id, .. }
        | ClientCommand::HandoffRequest { session_id, .. } => session_id == pane_session,
        _ => false,
    }
}

/// A command from the pane WebSocket: `Ok` to forward to the relay, or `Err` with the frame
/// that tells the page it was refused.
fn ws_inbound(cmd: ClientCommand, pane_session: &str) -> Result<ClientCommand, Box<LoggedEvent>> {
    if ws_command_allowed(&cmd, pane_session) {
        Ok(cmd)
    } else {
        Err(Box::new(ws_refusal_frame(&cmd, pane_session)))
    }
}

/// The frame a pane WebSocket gets for a command it may not send ([`ws_command_allowed`]), so
/// the page learns it was refused instead of waiting on a reply that never comes. It is a
/// `system.notice` (`subtype: "command_refused"`) at `seq` 0 like `replay_reset`: shown to
/// this socket only, never logged or broadcast. `detail` is `code=<ErrorCode>`: `no_session`
/// for a command naming another session or an invalid id, `not_allowed` for a command type
/// the pane may not send. The id the command named is requester text, so it stays out.
fn ws_refusal_frame(cmd: &ClientCommand, pane_session: &str) -> LoggedEvent {
    let named = match cmd {
        ClientCommand::PromptSend { session_id, .. }
        | ClientCommand::TurnAbort { session_id, .. }
        | ClientCommand::HandoffRequest { session_id, .. } => Some(session_id.as_str()),
        _ => None,
    };
    let (code, what) = match named {
        Some(sid) if !crate::relay::is_valid_session_id(sid) => {
            (ErrorCode::NoSession, "command refused: invalid session id")
        }
        Some(_) => (
            ErrorCode::NoSession,
            "command refused: it names a session other than this page's",
        ),
        None => (
            ErrorCode::NotAllowed,
            "command refused: this page may send only prompts, interrupts and handoffs",
        ),
    };
    LoggedEvent {
        seq: 0,
        ts_ms: 0,
        session_id: pane_session.to_string(),
        event: astrolabe_protocol::RelayEvent::SystemNotice {
            session_id: pane_session.to_string(),
            subtype: "command_refused".into(),
            message: format!("{what}. {}", code.hint()),
            detail: Some(format!("code={}", code.as_str())),
            hook: None,
        },
    }
}

/// Builds the initial WebSocket replay frames for a connecting pane. When `window.needs_reseed`
/// is set (e.g. `behind_retention`, `seq_ahead_of_head`, `append_gap`, `unclean_restart`,
/// `event_log_disabled`), prepends a `system.notice` with `subtype: "replay_reset"` so the pane
/// resets its transcript instead of silently appending across a missing gap.
fn ws_replay_frames(session_id: &str, window: crate::event_log::ReplayWindow) -> Vec<LoggedEvent> {
    let mut frames = Vec::with_capacity(window.events.len() + usize::from(window.needs_reseed.is_some()));
    if let Some(reason) = window.needs_reseed {
        frames.push(LoggedEvent {
            seq: 0,
            ts_ms: 0,
            session_id: session_id.to_string(),
            event: astrolabe_protocol::RelayEvent::SystemNotice {
                session_id: session_id.to_string(),
                subtype: "replay_reset".into(),
                message: reason.into(),
                detail: Some(format!(
                    "earliest_seq={}, latest_seq={}",
                    window.earliest_seq, window.latest_seq
                )),
                hook: None,
            },
        });
    }
    frames.extend(window.events);
    frames
}

/// Initial `last_sent_seq` cursor for a connecting WebSocket pane (matches `session_sock.rs`).
fn initial_ws_seq(last_seq: u64, window: &crate::event_log::ReplayWindow) -> u64 {
    if window.needs_reseed.is_some() {
        0
    } else {
        last_seq.min(window.latest_seq)
    }
}

async fn handle_ws(
    mut socket: WebSocket,
    session_id: String,
    mut rx: broadcast::Receiver<Arc<LoggedEvent>>,
    command_tx: Option<mpsc::UnboundedSender<ClientCommand>>,
    event_log: Option<Arc<Mutex<EventLog>>>,
    last_seq: u64,
    window: crate::event_log::ReplayWindow,
) {
    let mut last_sent_seq = initial_ws_seq(last_seq, &window);
    for entry in ws_replay_frames(&session_id, window) {
        last_sent_seq = last_sent_seq.max(entry.seq);
        if let Ok(json) = serde_json::to_string(&entry)
            && socket.send(Message::Text(json.into())).await.is_err()
        {
            return;
        }
    }

    loop {
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Ok(entry) => {
                        if entry.session_id != session_id || entry.seq <= last_sent_seq {
                            continue;
                        }
                        last_sent_seq = entry.seq;
                        if let Ok(json) = serde_json::to_string(entry.as_ref())
                            && socket.send(Message::Text(json.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let catchup = if let Some(log) = &event_log {
                            let guard = match log.lock() {
                                Ok(g) => g,
                                Err(p) => p.into_inner(),
                            };
                            guard.replay_window(&session_id, last_sent_seq)
                        } else {
                            crate::event_log::ReplayWindow::disabled(last_sent_seq, true)
                        };
                        let catchup_latest = catchup.latest_seq;
                        for entry in ws_replay_frames(&session_id, catchup) {
                            last_sent_seq = last_sent_seq.max(entry.seq);
                            if let Ok(json) = serde_json::to_string(&entry)
                                && socket.send(Message::Text(json.into())).await.is_err()
                            {
                                return;
                            }
                        }
                        last_sent_seq = last_sent_seq.max(catchup_latest);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(cmd) = serde_json::from_str::<ClientCommand>(&text)
                            && let Some(tx) = &command_tx
                        {
                            match ws_inbound(cmd, &session_id) {
                                Ok(cmd) => {
                                    let _ = tx.send(cmd);
                                }
                                Err(refusal) => {
                                    crate::relay_log!(
                                        "[astrolabe-relay] pane websocket command refused (only prompt.send, turn.abort and handoff.request for this pane's session). SessionId: {}",
                                        crate::relay::log_text(&session_id)
                                    );
                                    if let Ok(json) = serde_json::to_string(&refusal)
                                        && socket.send(Message::Text(json.into())).await.is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    _ => {}
                }
            }
        }
    }
}

pub fn build_router(state: HttpState) -> Router {
    Router::new()
        .route("/session/{id}", get(session_page))
        .route("/session/{id}/ws", get(session_ws))
        .route("/doc/api/files", get(api_get_file).put(api_put_file))
        .route("/doc/api/textfold", get(api_get_textfold))
        .route("/doc/{*path}", get(doc_page))
        .route("/assets/{*file}", get(serve_asset))
        .route("/api/files", get(api_get_file).put(api_put_file))
        .route("/api/textfold", get(api_get_textfold))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    fn test_state(roots: Vec<PathBuf>) -> (Router, Arc<Mutex<PaneAuthStore>>) {
        test_state_with(roots, "127.0.0.1:1".into())
    }

    fn test_state_with(roots: Vec<PathBuf>, textfold_addr: String) -> (Router, Arc<Mutex<PaneAuthStore>>) {
        let auth = Arc::new(Mutex::new(PaneAuthStore::default()));
        let events_tx = EventBus::new(16);
        let router = build_router(HttpState {
            port: 48110,
            auth: Arc::clone(&auth),
            events_tx,
            command_tx: None,
            event_log: None,
            allowed_roots: roots,
            web_dist_dir: PathBuf::from("/tmp"),
            textfold_addr,
        });
        (router, auth)
    }

    #[tokio::test]
    async fn the_reserved_and_malformed_session_ids_have_no_page() {
        let (app, _) = test_state(vec![]);
        for uri in ["/session/unattributed", "/session/a%20b"] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .header(header::HOST, "127.0.0.1:48110")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{uri}");
        }
        // The WebSocket route can't be upgraded in a oneshot test (its extractor refuses
        // first), so the check both routes call is tested directly.
        for id in ["unattributed", "", "a b", "\u{20ac}", &"a".repeat(65)] {
            let refused = refuse_session_id(id).map(|r| r.status());
            assert_eq!(refused, Some(StatusCode::NOT_FOUND), "{id:?}");
        }
        for id in ["cc-5e6f7a8b", "pi-1a2b3c4d", "ses_1", &"a".repeat(64)] {
            assert!(refuse_session_id(id).is_none(), "{id:?}");
        }
    }

    #[tokio::test]
    async fn rejects_bad_host_and_redeems_single_use_nonce_with_scoped_cookie() {
        let (app, auth) = test_state(vec![]);

        // Wrong Host header -> 403
        let bad = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/session/ses_1")
                    .header(header::HOST, "localhost:48110")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad.status(), StatusCode::FORBIDDEN);

        // Mint nonce and redeem -> 302 stripping ?nonce= and setting /session/ cookie
        let nonce = auth
            .lock()
            .unwrap()
            .mint_nonce(PaneScope::Session, "ses_1".into(), Instant::now())
            .unwrap();

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/session/ses_1?nonce={nonce}"))
                    .header(header::HOST, "127.0.0.1:48110")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FOUND);
        assert_eq!(resp.headers().get(header::LOCATION).unwrap(), "/session/ses_1");
        let set_cookie = resp
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(set_cookie.contains("Path=/session/ses_1;"), "{set_cookie}");
        assert!(set_cookie.contains("HttpOnly"));

        // Replaying the same nonce fails with 401
        let replay = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/session/ses_1?nonce={nonce}"))
                    .header(header::HOST, "127.0.0.1:48110")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(replay.status(), StatusCode::UNAUTHORIZED);

        // Using the redeemed cookie on /session/ses_1 succeeds with strict CSP
        let cookie_pair = set_cookie.split(';').next().unwrap();
        let ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/session/ses_1")
                    .header(header::HOST, "127.0.0.1:48110")
                    .header(header::COOKIE, cookie_pair)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        let csp = ok
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(csp.contains("default-src 'none'"));
        assert!(csp.contains("ws://127.0.0.1:48110"));

        // The ses_1 cookie MUST NOT open another session's page.
        let other = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/session/ses_2")
                    .header(header::HOST, "127.0.0.1:48110")
                    .header(header::COOKIE, cookie_pair)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(other.status(), StatusCode::UNAUTHORIZED);

        // A nonce minted for ses_1 MUST NOT be redeemed on ses_2's page.
        let nonce = auth
            .lock()
            .unwrap()
            .mint_nonce(PaneScope::Session, "ses_1".into(), Instant::now())
            .unwrap();
        let swapped = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/session/ses_2?nonce={nonce}"))
                    .header(header::HOST, "127.0.0.1:48110")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(swapped.status(), StatusCode::FORBIDDEN);
        assert!(swapped.headers().get(header::SET_COOKIE).is_none());

        // Session cookie MUST NOT authorize /api/files (requires /doc/ cookie)
        let cross_scope = app
            .oneshot(
                Request::builder()
                    .uri("/api/files?path=/tmp/foo.md")
                    .header(header::HOST, "127.0.0.1:48110")
                    .header(header::COOKIE, cookie_pair)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cross_scope.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn api_files_enforces_doc_cookie_cas_and_instruction_gate() {
        let dir = std::env::temp_dir().join(format!("astrolabe-http-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("doc.md");
        fs::write(&file, "# Hello\n").unwrap();

        let (app, auth) = test_state(vec![dir.clone()]);
        let nonce = auth
            .lock()
            .unwrap()
            .mint_nonce(PaneScope::Doc, "doc.md".into(), Instant::now())
            .unwrap();
        let redeemed = auth
            .lock()
            .unwrap()
            .redeem_nonce(&nonce, Instant::now())
            .unwrap();
        let doc_cookie = redeemed
            .set_cookie_header
            .split(';')
            .next()
            .unwrap()
            .to_string();

        // GET /api/files succeeds with /doc/ cookie
        let get_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/files?path={}", file.display()))
                    .header(header::HOST, "127.0.0.1:48110")
                    .header(header::COOKIE, &doc_cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get_resp.status(), StatusCode::OK);

        // PUT with stale CAS -> 409 Conflict
        let put_stale = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/files")
                    .header(header::HOST, "127.0.0.1:48110")
                    .header(header::COOKIE, &doc_cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "path": file.display().to_string(),
                            "content": "# Changed\n",
                            "expectedSha256": "0000",
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_stale.status(), StatusCode::CONFLICT);

        // Asset path traversal -> 403
        let trav = app
            .oneshot(
                Request::builder()
                    .uri("/assets/../etc/passwd")
                    .header(header::HOST, "127.0.0.1:48110")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(trav.status(), StatusCode::FORBIDDEN);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn textfold_asks_for_the_exact_file_and_passes_no_failure_on_as_an_answer() {
        use tokio::io::AsyncBufReadExt as _;
        let dir = std::env::temp_dir().join(format!("astrolabe-http-textfold-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let name = "R&D #2 100%+?\r\nX-Evil: 1 \u{e9}.md";
        fs::write(dir.join(name), "# Hello\n").unwrap();

        // Stands in for the sidecar: gives back the request's lines, and answers each status in turn.
        let sidecar = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = sidecar.local_addr().unwrap().to_string();
        let seen = tokio::spawn(async move {
            let mut seen = Vec::new();
            for status in ["200 OK", "404 Not Found"] {
                let (stream, _) = sidecar.accept().await.unwrap();
                let mut stream = tokio::io::BufReader::new(stream);
                let mut lines = Vec::new();
                loop {
                    let mut line = String::new();
                    stream.read_line(&mut line).await.unwrap();
                    if line.trim_end().is_empty() {
                        break;
                    }
                    lines.push(line.trim_end().to_owned());
                }
                seen.push(lines);
                let answer = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\r\n{{\"sections\":[]}}");
                stream.get_mut().write_all(answer.as_bytes()).await.unwrap();
            }
            seen
        });

        let (app, auth) = test_state_with(vec![dir.clone()], addr.clone());
        let nonce = auth.lock().unwrap().mint_nonce(PaneScope::Doc, "doc.md".into(), Instant::now()).unwrap();
        let redeemed = auth.lock().unwrap().redeem_nonce(&nonce, Instant::now()).unwrap();
        let cookie = redeemed.set_cookie_header.split(';').next().unwrap().to_string();
        let encoded = "R%26D%20%232%20100%25%2B%3F%0D%0AX-Evil%3A%201%20%C3%A9.md";
        for want in [StatusCode::OK, StatusCode::BAD_GATEWAY] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/textfold?path={}/{encoded}", dir.display()))
                        .header(header::HOST, "127.0.0.1:48110")
                        .header(header::COOKIE, &cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), want);
        }
        let real = fs::canonicalize(&dir).unwrap();
        for lines in seen.await.unwrap() {
            assert_eq!(lines.len(), 3, "{lines:?}");
            assert_eq!(lines[0], format!("GET /api/doc?path={}/{encoded} HTTP/1.0", real.display()));
            assert_eq!(lines[1], format!("Host: {addr}"));
        }
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod ws_command_tests {
    use super::ws_command_allowed;
    use astrolabe_protocol::ClientCommand;

    fn cmd(json: &str) -> ClientCommand {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn the_pane_websocket_sends_only_prompts_interrupts_and_handoffs_to_its_url_session() {
        assert!(ws_command_allowed(&cmd(r#"{"type":"prompt.send","sessionId":"cc-a","text":"hi"}"#), "cc-a"));
        assert!(ws_command_allowed(&cmd(r#"{"type":"turn.abort","sessionId":"cc-a","cancelQueued":false}"#), "cc-a"));
        assert!(ws_command_allowed(&cmd(r#"{"type":"handoff.request","sessionId":"cc-a","target":"terminal"}"#), "cc-a"));
        assert!(!ws_command_allowed(&cmd(r#"{"type":"prompt.send","sessionId":"cc-b","text":"hi"}"#), "cc-a"));
        assert!(!ws_command_allowed(
            &cmd(r#"{"type":"session.set_permission_mode","sessionId":"cc-a","mode":"acceptEdits"}"#),
            "cc-a"
        ));
    }

    /// CAM-2594: a refused command, a bad or foreign session id above all, gets a frame back
    /// naming an existing error code, not only a log line on the relay.
    #[test]
    fn a_refused_pane_command_gets_a_command_refused_notice_with_its_error_code() {
        use astrolabe_protocol::RelayEvent;
        let ok = r#"{"type":"prompt.send","sessionId":"cc-a","text":"hi"}"#;
        assert!(super::ws_inbound(cmd(ok), "cc-a").is_ok());
        let cases = [
            (
                r#"{"type":"prompt.send","sessionId":"bad id\n","text":"hi"}"#,
                "no_session",
                "invalid session id",
            ),
            (
                r#"{"type":"turn.abort","sessionId":"unattributed","cancelQueued":false}"#,
                "no_session",
                "invalid session id",
            ),
            (
                r#"{"type":"prompt.send","sessionId":"cc-b","text":"hi"}"#,
                "no_session",
                "other than this page's",
            ),
            (
                r#"{"type":"session.set_permission_mode","sessionId":"cc-a","mode":"acceptEdits"}"#,
                "not_allowed",
                "only prompts",
            ),
        ];
        for (json, code, what) in cases {
            let frame = super::ws_inbound(cmd(json), "cc-a")
                .expect_err("a refused command must answer the page, not vanish");
            assert_eq!(frame.seq, 0, "{json}: a local frame, never a logged seq");
            assert_eq!(frame.session_id, "cc-a");
            let RelayEvent::SystemNotice {
                session_id,
                subtype,
                message,
                detail,
                hook: _,
            } = &frame.event
            else {
                panic!("{json}: not a system.notice: {:?}", frame.event);
            };
            assert_eq!(session_id, "cc-a");
            assert_eq!(subtype, "command_refused");
            assert!(message.contains(what), "{json}: {message}");
            assert_eq!(
                detail.as_deref(),
                Some(format!("code={code}").as_str()),
                "{json}"
            );
            // The requester's id is never echoed back.
            assert!(
                !message.contains("bad id") && !message.contains("cc-b"),
                "{message}"
            );
            let wire: serde_json::Value = serde_json::to_value(&frame).unwrap();
            assert_eq!(wire["event"]["type"], "system.notice", "{wire}");
        }
    }

    #[test]
    fn ws_replay_frames_signals_replay_reset_when_reseed_is_required() {
        use super::ws_replay_frames;
        use crate::event_log::{LoggedEvent, ReplayWindow};
        use astrolabe_protocol::RelayEvent;

        let ev = LoggedEvent {
            seq: 10,
            ts_ms: 1,
            session_id: "cc-1".into(),
            event: RelayEvent::TurnDelta {
                session_id: "cc-1".into(),
                message_id: "m1".into(),
                kind: "text".into(),
                delta: "hi".into(),
                block_index: Some(0),
                parent_tool_use_id: None,
            },
        };

        // Incremental replay: no reset notice, and initial cursor stays at last_seq.min(latest_seq).
        let inc_window = ReplayWindow {
            needs_reseed: None,
            earliest_seq: 1,
            latest_seq: 10,
            events: vec![ev.clone()],
        };
        assert_eq!(super::initial_ws_seq(8, &inc_window), 8);
        let inc = ws_replay_frames("cc-1", inc_window);
        assert_eq!(inc.len(), 1);
        assert_eq!(inc[0].seq, 10);

        // Incomplete replay: initial cursor resets to 0 and prepends SystemNotice replay_reset.
        let reset_window = ReplayWindow {
            needs_reseed: Some("behind_retention"),
            earliest_seq: 10,
            latest_seq: 10,
            events: vec![ev],
        };
        assert_eq!(super::initial_ws_seq(2, &reset_window), 0);
        let reset = ws_replay_frames("cc-1", reset_window);
        assert_eq!(reset.len(), 2);
        assert_eq!(reset[0].seq, 0);
        assert!(matches!(
            &reset[0].event,
            RelayEvent::SystemNotice { subtype, message, .. }
            if subtype == "replay_reset" && message == "behind_retention"
        ));
        assert_eq!(reset[1].seq, 10);
    }
}
